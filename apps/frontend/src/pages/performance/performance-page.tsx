import {
  DASHBOARD_INTERVAL_STORAGE_KEY,
  DASHBOARD_PERIOD_STORAGE_KEY,
  pickForPortfolioRange,
  portfolioViewForPick,
  rangePick,
  type DashboardPeriodPick,
} from "@/features/spending/lib/dashboard-period-sync";
import { DatePeriodPicker } from "@/features/spending/components/date-period-picker";
import {
  addMonthsToMonthKey,
  monthRange,
  parseMonthKey,
} from "@/features/spending/lib/month-period";
import { parseCalendarYear, yearRange } from "@/features/spending/lib/year-period";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { useSettingsContext } from "@/lib/settings-provider";
import { PrivacyToggle } from "@/components/privacy-toggle";
import { ReturnMethodToggle } from "@/components/return-percent";
import { useAccounts } from "@/hooks/use-accounts";
import { usePersistentState } from "@/hooks/use-persistent-state";
import { useIsMobileViewport } from "@/hooks/use-platform";
import {
  getPerformanceDateRangeForRequest,
  isAllTimeDateRange,
} from "@/lib/performance-date-range";
import { DateRange, TrackedItem } from "@/lib/types";
import { parseLocalDate } from "@/lib/utils";
import {
  Button,
  DateRangeSelector,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  Icons,
} from "@wealthfolio/ui";
import { isSameDay, subDays, subMonths } from "date-fns";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { AddChartPicker } from "./comparison-picker";
import { MonthlyReturnsCard } from "./monthly-returns-card";
import {
  PERFORMANCE_HIDDEN_DATE_RANGES,
  performanceChartElementId,
  PerformanceChartCard,
  sortComparisonItems,
  usePerformanceChartCard,
} from "./performance-chart-card";
import {
  addPerformanceChart,
  benchmarksOnOtherCharts,
  duplicatePerformanceChart,
  MAX_PERFORMANCE_CHARTS,
  movePerformanceChart,
  newPerformanceChartId,
  PRIMARY_CHART_ID,
  removePerformanceChart,
  type PerformanceChartConfig,
  DEFAULT_EXTRA_CHARTS,
  isSingleItemKind,
  type PerformanceCardKind,
} from "./performance-charts";
import { RealizedGainsCard } from "./realized-gains-card";
import {
  ALL_PORTFOLIO_ITEM,
  migratePerformanceSelectedItemId,
  migratePerformanceSelectedItems,
  prunePerformanceSelectedItems,
} from "./performance-selection";

export default function PerformancePage() {
  const isMobile = useIsMobileViewport();
  const [storedSelectedItems, setSelectedItems] = usePersistentState<TrackedItem[]>(
    "performance:selectedItems",
    [ALL_PORTFOLIO_ITEM],
  );
  const [storedSelectedItemId, setSelectedItemId] = usePersistentState<string | null>(
    "performance:selectedItemId",
    null,
  );
  const { settings } = useSettingsContext();
  const todayISO = formatZonedDateKey(new Date(), settings?.timezone);
  const today = useMemo(() => parseLocalDate(todayISO), [todayISO]);
  const [savedDateRange, setSavedDateRange] = usePersistentState<DateRange | undefined | null>(
    "performance:dateRange",
    null,
  );
  const [sharedPick, setSharedPick] = usePersistentState<DashboardPeriodPick | null>(
    DASHBOARD_PERIOD_STORAGE_KEY,
    null,
  );
  const [, setDashboardPreset] = usePersistentState<string>(DASHBOARD_INTERVAL_STORAGE_KEY, "3M");
  // Once any dashboard tab has picked a period, show the range Investments shows.
  const sharedRange = useMemo(() => {
    const view = sharedPick && portfolioViewForPick(sharedPick, todayISO);
    if (!view) return null;
    // Performance has no 1D preset, and its All time preset starts at local 1970-01-01.
    if (view.code === "1D") return { from: subDays(today, 7), to: today };
    if (view.code === "ALL") return { from: new Date(1970, 0, 1), to: today };
    return view.range;
  }, [sharedPick, today, todayISO]);
  const dateRange = useMemo(
    () =>
      sharedRange ??
      (savedDateRange === null ? { from: subMonths(today, 12), to: today } : savedDateRange),
    [sharedRange, savedDateRange, today],
  );
  // The stored kind distinguishes an explicit 1970 period from the legacy All Time date sentinel.
  const isExplicitRange =
    sharedRange !== null &&
    (sharedPick?.kind === "month" || sharedPick?.kind === "year" || sharedPick?.kind === "range");
  const requestedDateRange = isExplicitRange
    ? dateRange
    : getPerformanceDateRangeForRequest(dateRange);
  const setDateRange = (
    range: DateRange | undefined,
    pick = pickForPortfolioRange(range, todayISO),
  ) => {
    setSavedDateRange(range);
    if (!pick) return;
    setSharedPick(pick);
    if (pick.kind === "portfolio") setDashboardPreset(pick.code);
  };

  useEffect(() => {
    if (!dateRange?.from || !dateRange?.to) return;
    if (isSameDay(dateRange.from, subDays(today, 1)) && isSameDay(dateRange.to, today)) {
      setSavedDateRange({ from: subDays(today, 7), to: today });
    }
  }, [dateRange, setSavedDateRange, today]);
  // Scope selectors include hidden accounts and mixed account types. Resolve
  // their names from the full inventory; the backend applies report eligibility.
  const {
    accounts,
    isLoading: isAccountsLoading,
    isError: isAccountsError,
    error: accountsError,
  } = useAccounts({
    filterActive: false,
    includeArchived: true,
  });

  const selectedItems = useMemo(() => {
    const migrated = migratePerformanceSelectedItems(storedSelectedItems);
    if (isAccountsLoading || isAccountsError) return migrated;
    // Reconcile before both fetching and bridging so neither can reuse stale IDs.
    return prunePerformanceSelectedItems(migrated, new Set(accounts.map((account) => account.id)));
  }, [accounts, isAccountsLoading, isAccountsError, storedSelectedItems]);
  const selectedItemId = migratePerformanceSelectedItemId(storedSelectedItemId);

  useEffect(() => {
    if (selectedItems !== storedSelectedItems) {
      // A bridge or user action may have replaced this snapshot already (also
      // when StrictMode replays mount effects). Never overwrite that newer list.
      setSelectedItems((current) => (current === storedSelectedItems ? selectedItems : current));
    }
  }, [selectedItems, setSelectedItems, storedSelectedItems]);

  useEffect(() => {
    if (selectedItemId !== storedSelectedItemId) {
      setSelectedItemId((current) => (current === storedSelectedItemId ? selectedItemId : current));
    }
  }, [selectedItemId, setSelectedItemId, storedSelectedItemId]);

  useEffect(() => {
    if (isAccountsLoading || isAccountsError) {
      return;
    }
    const selectedItemStillPresent =
      !selectedItemId || selectedItems.some((item) => item.id === selectedItemId);
    if (!selectedItemStillPresent) {
      setSelectedItemId((current) => (current === selectedItemId ? null : current));
    }
  }, [isAccountsLoading, isAccountsError, selectedItemId, selectedItems, setSelectedItemId]);

  // The first card's id moves with it, so its on-screen state follows when cards move.
  const [firstCard, setFirstCard] = usePersistentState<{ id: string; kind: PerformanceCardKind }>(
    "performance:firstCard",
    { id: PRIMARY_CHART_ID, kind: "comparison" },
  );

  const accountNamesById = useMemo(() => {
    const map = new Map<string, string>();
    for (const account of accounts) map.set(account.id.toLowerCase(), account.name);
    return map;
  }, [accounts]);

  const accountsStatus = {
    isAccountsLoading,
    isAccountsError,
    accountsError: accountsError ?? null,
  };
  const knownAccountIds = useMemo(() => new Set(accounts.map((account) => account.id)), [accounts]);
  const [storedExtraCharts, setExtraCharts] = usePersistentState<PerformanceChartConfig[]>(
    "performance:extraCharts",
    DEFAULT_EXTRA_CHARTS,
  );
  // Each further chart's items, reconciled with the accounts as the first chart's are.
  const reconcileChart = useCallback(
    (chart: PerformanceChartConfig): PerformanceChartConfig => {
      const migrated = migratePerformanceSelectedItems(chart.items);
      const items =
        isAccountsLoading || isAccountsError
          ? migrated
          : prunePerformanceSelectedItems(migrated, knownAccountIds);
      const selectedId = migratePerformanceSelectedItemId(chart.selectedItemId);
      return {
        ...chart,
        items,
        selectedItemId: items.some((item) => item.id === selectedId) ? selectedId : null,
      };
    },
    [isAccountsError, isAccountsLoading, knownAccountIds],
  );
  const extraCharts = useMemo(
    () => storedExtraCharts.map(reconcileChart),
    [reconcileChart, storedExtraCharts],
  );
  const charts: PerformanceChartConfig[] = [
    { id: firstCard.id, items: selectedItems, selectedItemId, kind: firstCard.kind },
    ...extraCharts,
  ];
  // The first chart lives in the page's original keys, so a saved comparison
  // keeps working; the others are saved as a list.
  const setCharts = (next: PerformanceChartConfig[]) => {
    const [first, ...rest] = next;
    if (!first) return;
    setSelectedItems(first.items);
    setSelectedItemId(first.selectedItemId);
    setFirstCard({ id: first.id, kind: first.kind ?? "comparison" });
    setExtraCharts(rest);
  };
  const updateExtraChart = (
    id: string,
    update: (chart: PerformanceChartConfig) => PerformanceChartConfig,
  ) =>
    // An edit starts from what the card shows, without deleted accounts.
    setExtraCharts((current) =>
      current.map((chart) => (chart.id === id ? update(reconcileChart(chart)) : chart)),
    );

  // The "ALL" calendar starts where the first comparison's history does.
  const firstComparisonId = charts.find((chart) => !isSingleItemKind(chart.kind))?.id;
  const [allTimeFrom, setAllTimeFrom] = useState<Date | undefined>();

  const [chartToReveal, setChartToReveal] = useState<string | null>(null);
  // With one comparison, it fills the window; with several, each keeps a fixed height.
  const isOneOfSeveral = charts.filter((chart) => !isSingleItemKind(chart.kind)).length > 1;

  const renderActions = (index: number) => (
    <PerformanceChartActions
      index={index}
      count={charts.length}
      onDuplicate={() =>
        setCharts(duplicatePerformanceChart(charts, index, newPerformanceChartId()))
      }
      onMove={(offset) => setCharts(movePerformanceChart(charts, index, offset))}
      onRemove={() => setCharts(removePerformanceChart(charts, index))}
    />
  );

  // A new chart lands at the bottom, out of sight of the button that added it.
  useEffect(() => {
    if (!chartToReveal || !extraCharts.some((chart) => chart.id === chartToReveal)) return;
    const reduceMotion = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
    document
      .getElementById(performanceChartElementId(chartToReveal))
      ?.scrollIntoView({ behavior: reduceMotion ? "auto" : "smooth", block: "start" });
    setChartToReveal(null);
  }, [chartToReveal, extraCharts]);

  // The limit hides the button; a full page has no chart to add.
  const addChart = charts.length < MAX_PERFORMANCE_CHARTS && (
    <AddChartPicker
      isMobile={isMobile}
      suggestions={benchmarksOnOtherCharts(charts, null)}
      onAdd={(items, kind) => {
        const id = newPerformanceChartId();
        setCharts(addPerformanceChart(charts, sortComparisonItems(items), id, kind));
        setChartToReveal(id);
      }}
    />
  );
  const periodSelector = (
    <DateRangeSelector
      asOf={today}
      value={dateRange}
      onChange={setDateRange}
      hiddenRanges={PERFORMANCE_HIDDEN_DATE_RANGES}
      allTimeFrom={allTimeFrom}
      useAllTimeSentinel={!isExplicitRange}
      renderCustomPicker={({ range, isAllTime, isCustomRange }) => {
        const month =
          sharedPick?.kind === "month" && parseMonthKey(sharedPick.monthKey)
            ? sharedPick.monthKey
            : null;
        const year =
          sharedPick?.kind === "year" ? parseCalendarYear(sharedPick.year, todayISO) : null;
        return (
          <DatePeriodPicker
            appearance="header"
            customMonth={month}
            customYear={year}
            customRange={isCustomRange && !month && year === null ? range : undefined}
            initialCustomRange={range}
            maxMonth={addMonthsToMonthKey(todayISO.slice(0, 7), -1)}
            maxYear={today.getFullYear() - 1}
            onCustomMonthChange={(monthKey) =>
              monthKey
                ? setDateRange(monthRange(monthKey), { kind: "month", monthKey })
                : setDateRange(undefined)
            }
            onCustomYearChange={(year) =>
              year !== null
                ? setDateRange(yearRange(year), { kind: "year", year })
                : setDateRange(undefined)
            }
            onCustomRangeChange={(next) => {
              if (
                isAllTime &&
                next?.from &&
                range?.from &&
                isSameDay(next.from, range.from) &&
                next.to &&
                range.to &&
                isSameDay(next.to, range.to)
              ) {
                setDateRange(dateRange);
                return;
              }
              const pick =
                next?.from && next.to && isAllTimeDateRange(next)
                  ? rangePick({ from: next.from, to: next.to })
                  : undefined;
              setDateRange(next, pick);
            }}
            onClear={isAllTime ? undefined : () => setDateRange(undefined)}
          />
        );
      }}
    />
  );

  return (
    <>
      {/* Keep tablet filters below the tabs; wide screens have room in the header. */}
      <div className="pointer-events-auto mb-4 hidden items-center justify-end gap-2 md:flex xl:fixed xl:end-4 xl:top-4 xl:z-20 xl:mb-0">
        {periodSelector}
        {!isMobile && addChart}
      </div>

      <div className="flex flex-col space-y-4">
        <div className="flex flex-wrap items-center justify-end gap-2 md:hidden">
          <ReturnMethodToggle size="compact" />
          <PrivacyToggle variant="ghost" />
          {isMobile && addChart}
          {periodSelector}
        </div>
        {/* Both apply to every chart; phones show them with the filters above. */}
        <div className="hidden items-center justify-end gap-2 md:flex">
          <ReturnMethodToggle size="compact" />
          <PrivacyToggle variant="ghost" />
        </div>

        {charts.map((chart, index) => {
          const actions = renderActions(index);
          const onItemChange = (item: TrackedItem) => {
            if (index === 0) {
              setSelectedItems([item]);
              setSelectedItemId(null);
            } else {
              updateExtraChart(chart.id, (current) => ({
                ...current,
                items: [item],
                selectedItemId: null,
              }));
            }
          };
          if (chart.kind === "monthly") {
            return (
              <MonthlyReturnsCard
                key={chart.id}
                id={performanceChartElementId(chart.id)}
                item={chart.items[0] ?? ALL_PORTFOLIO_ITEM}
                onItemChange={onItemChange}
                today={todayISO}
                isMobile={isMobile}
                actions={actions}
                isAccountsPending={isAccountsLoading}
              />
            );
          }
          if (chart.kind === "realized") {
            return (
              <RealizedGainsCard
                key={chart.id}
                id={performanceChartElementId(chart.id)}
                item={chart.items[0] ?? ALL_PORTFOLIO_ITEM}
                onItemChange={onItemChange}
                dateRange={requestedDateRange}
                today={todayISO}
                isMobile={isMobile}
                actions={actions}
                isAccountsPending={isAccountsLoading}
              />
            );
          }
          return (
            <ComparisonChart
              key={chart.id}
              chart={chart}
              setItems={
                index === 0
                  ? setSelectedItems
                  : (update) =>
                      updateExtraChart(chart.id, (current) => ({
                        ...current,
                        items: typeof update === "function" ? update(current.items) : update,
                      }))
              }
              setSelectedItemId={
                index === 0
                  ? setSelectedItemId
                  : (id) =>
                      updateExtraChart(chart.id, (current) => ({ ...current, selectedItemId: id }))
              }
              onAllTimeFrom={chart.id === firstComparisonId ? setAllTimeFrom : undefined}
              dateRange={requestedDateRange}
              accountNamesById={accountNamesById}
              {...accountsStatus}
              isMobile={isMobile}
              suggestedBenchmarks={benchmarksOnOtherCharts(charts, index)}
              actions={actions}
              isOneOfSeveral={isOneOfSeveral}
            />
          );
        })}
      </div>
    </>
  );
}

interface ComparisonChartProps {
  chart: PerformanceChartConfig;
  setItems: (update: TrackedItem[] | ((items: TrackedItem[]) => TrackedItem[])) => void;
  setSelectedItemId: (id: string | null) => void;
  /** Given to the first comparison, which sets where the "ALL" calendar starts. */
  onAllTimeFrom?: (date: Date | undefined) => void;
  dateRange: DateRange | undefined;
  accountNamesById: Map<string, string>;
  isAccountsLoading: boolean;
  isAccountsError: boolean;
  accountsError: Error | null;
  isMobile: boolean;
  suggestedBenchmarks: TrackedItem[];
  actions: ReactNode;
  isOneOfSeveral: boolean;
}

/** A comparison card. Keyed by its card's id, its on-screen state moves with it. */
function ComparisonChart({
  chart,
  onAllTimeFrom,
  suggestedBenchmarks,
  actions,
  isOneOfSeveral,
  ...options
}: ComparisonChartProps) {
  const card = usePerformanceChartCard({
    ...options,
    items: chart.items,
    selectedItemId: chart.selectedItemId,
    isValuation: chart.kind === "valuation",
  });
  // A new Date each render: only a different day is passed on.
  const allTimeFromTime = card.allTimeFrom?.getTime();
  useEffect(() => {
    onAllTimeFrom?.(allTimeFromTime === undefined ? undefined : new Date(allTimeFromTime));
  }, [allTimeFromTime, onAllTimeFrom]);
  return (
    <PerformanceChartCard
      id={performanceChartElementId(chart.id)}
      card={card}
      suggestedBenchmarks={suggestedBenchmarks}
      actions={actions}
      isOneOfSeveral={isOneOfSeveral}
    />
  );
}

/** The card's menu. Moving and removing keep at least one chart on the page. */
function PerformanceChartActions({
  index,
  count,
  onDuplicate,
  onMove,
  onRemove,
}: {
  index: number;
  count: number;
  onDuplicate: () => void;
  onMove: (offset: -1 | 1) => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const canDuplicate = count < MAX_PERFORMANCE_CHARTS;
  if (!canDuplicate && count <= 1) return null;
  return (
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="ghost"
            size="icon"
            className="size-8"
            aria-label={t("performance:charts.actions")}
          />
        }
      >
        <Icons.MoreHorizontal className="h-4 w-4" />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-44">
        {canDuplicate && (
          <DropdownMenuItem onClick={onDuplicate}>
            <Icons.Copy className="me-2 h-4 w-4" />
            {t("performance:charts.duplicate")}
          </DropdownMenuItem>
        )}
        {index > 0 && (
          <DropdownMenuItem onClick={() => onMove(-1)}>
            <Icons.ArrowUp className="me-2 h-4 w-4" />
            {t("performance:charts.move_up")}
          </DropdownMenuItem>
        )}
        {index < count - 1 && (
          <DropdownMenuItem onClick={() => onMove(1)}>
            <Icons.ArrowDown className="me-2 h-4 w-4" />
            {t("performance:charts.move_down")}
          </DropdownMenuItem>
        )}
        {count > 1 && (
          <DropdownMenuItem onClick={onRemove} className="text-destructive">
            <Icons.Trash className="me-2 h-4 w-4" />
            {t("performance:charts.remove")}
          </DropdownMenuItem>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
