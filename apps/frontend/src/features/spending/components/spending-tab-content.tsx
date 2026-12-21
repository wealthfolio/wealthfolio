import { ExpandablePercent } from "@/components/expandable-percent";
import { getCategoryLabel } from "@/lib/taxonomy-labels";
import { getBudgetGroupLabel } from "@/features/spending/lib/labels";
import { useCallback, useEffect, useMemo, useRef, useState, type FC } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useSearchParams } from "react-router-dom";
import {
  Bar,
  BarChart,
  Cell,
  ReferenceArea,
  ReferenceLine,
  ResponsiveContainer,
  Tooltip,
  Treemap,
  XAxis,
} from "recharts";

import { DashboardCard } from "@/components/dashboard-card";
import { DashboardSectionHeader, DashboardSectionLink } from "@/components/dashboard-section";
import { PrivacyToggle } from "@/components/privacy-toggle";
import { useAccounts } from "@/hooks/use-accounts";
import { useBalancePrivacy } from "@/hooks/use-balance-privacy";
import { useTaxonomy } from "@/hooks/use-taxonomies";
import { useSettingsContext } from "@/lib/settings-provider";
import type { DateRange, TaxonomyCategory } from "@/lib/types";
import { useChartRangeSelection } from "@/hooks/use-chart-range-selection";
import { cn, formatDateISO, parseLocalDate } from "@/lib/utils";
import Balance from "@/pages/dashboard/balance";

import {
  Icons,
  PrivacyAmount,
  Skeleton,
  stripBidiControls,
  useAmountFormatting,
  type FormattingApi,
  useDateFormatting,
  useNumberFormatting,
} from "@wealthfolio/ui";
import { usePersistentState } from "@/hooks/use-persistent-state";

import { useBudget } from "../hooks/use-budget";
import { useCashActivities, useToReviewCount } from "../hooks/use-cash-activities";
import { useCategorizationRules } from "../hooks/use-categorization-rules";
import { useSpendingReport } from "../hooks/use-spending-report";
import { useSpendingSettings } from "../hooks/use-spending-settings";
import { comparisonBuckets, type ComparisonChartRow } from "../lib/chart-comparison";
import { SAVINGS_ROW_COLOR, SAVINGS_ROW_ID, buildWhereItWentRows } from "../lib/category-rollup";
import {
  DASHBOARD_INTERVAL_STORAGE_KEY,
  DASHBOARD_PERIOD_STORAGE_KEY,
  portfolioPresetForSpendingPeriod,
  rangePick,
  spendingPeriodRange,
  spendingViewForPick,
  stepDashboardPeriod,
  type DashboardPeriodPick,
  type DashboardPresetPick,
  type PresetWindow,
  type SpendingPeriodView,
} from "../lib/dashboard-period-sync";
import {
  SPENDING_RANGE_FROM_PARAM,
  SPENDING_RANGE_TO_PARAM,
  spendingRangeFromParams,
  type SpendingDateRange,
} from "../lib/date-range-params";
import {
  SPENDING_MONTH_PARAM,
  SPENDING_MONTH_STORAGE_KEY,
  addMonthsToMonthKey,
  localDateFromParts,
  monthKeyFromParts,
  monthLabel,
  monthRange,
  parseMonthKey,
} from "../lib/month-period";
import { buildCashflowUrl, spendingActivityHref } from "../lib/navigation";
import {
  INSIGHTS_PERIOD_STORAGE_KEY,
  SPENDING_INTERVAL_STORAGE_KEY,
} from "../lib/period-preferences";
import { SPENDING_THEME, themeBg, type Palette } from "../lib/theme";
import {
  addCalendarDays,
  addCalendarMonths,
  calendarDaysBetweenInclusive,
  daysInCalendarMonth,
  formatZonedDateKey,
  getZonedDateParts,
  localDateBoundaryToISOString,
  localDateParts,
  zonedCalendarDateBoundaryToDate,
} from "../lib/timezone";
import { BudgetLineChartCard } from "./budget-line-chart-card";
import { CashFlowStrip } from "./cash-flow-strip";
import { EventsCard } from "./events-card";
import { ObligationsCard } from "./obligations-card";
import { RecentActivityCard } from "./recent-activity-card";
import { SpendingCategoryRow } from "./spending-category-row";
import { SpendingDeltaLine } from "./spending-delta-line";
import { SpendingPeriodSelector } from "./spending-period-toggle";
import { PeriodNavigation } from "./period-navigation";
import { parseCalendarYear, SPENDING_YEAR_PARAM, yearLabel, yearRange } from "../lib/year-period";

const FUTURE_BAR = "var(--muted)";
const SPENDING_TAXONOMY = "spending_categories";
type SpendingDashboardPeriod = "1W" | "MTD" | "LAST_MONTH" | "3M" | "6M" | "YTD" | "1Y";

type SpendingSelection =
  | { kind: "period"; code: SpendingDashboardPeriod }
  | { kind: "year"; year: number; restoreCode: SpendingDashboardPeriod }
  | { kind: "month"; monthKey: string; restoreCode: SpendingDashboardPeriod }
  | {
      kind: "range";
      range: SpendingDateRange;
      restoreCode: SpendingDashboardPeriod;
      preset?: DashboardPresetPick;
      presetWindow?: PresetWindow;
    };

const SPENDING_DASHBOARD_PERIODS: SpendingDashboardPeriod[] = [
  "1W",
  "MTD",
  "LAST_MONTH",
  "3M",
  "6M",
  "YTD",
  "1Y",
];

const DEFAULT_INTERVAL: SpendingDashboardPeriod = "MTD";
const INTERVAL_DESCRIPTIONS: Record<SpendingDashboardPeriod, string> = {
  "1W": "spending:tabContent.interval1W",
  MTD: "spending:tabContent.intervalMtd",
  LAST_MONTH: "spending:tabContent.intervalLastMonth",
  "3M": "spending:tabContent.interval3M",
  "6M": "spending:tabContent.interval6M",
  YTD: "spending:tabContent.intervalYtd",
  "1Y": "spending:tabContent.interval1Y",
};

// The insights stages, surfaced as a "Dig deeper" strip under Recent
// activity. Mirrors the StageNav on the /insights spending tab.
const INSIGHT_STAGES = [
  {
    stage: "where",
    labelKey: "spending:tabContent.stageWhereLabel",
    subKey: "spending:tabContent.stageWhereSub",
    Icon: Icons.PieChart,
  },
  {
    stage: "changed",
    labelKey: "spending:tabContent.stageChangedLabel",
    subKey: "spending:tabContent.stageChangedSub",
    Icon: Icons.TrendingUp,
  },
  {
    stage: "when",
    labelKey: "spending:tabContent.stageWhenLabel",
    subKey: "spending:tabContent.stageWhenSub",
    Icon: Icons.Calendar,
  },
  {
    stage: "recurring",
    labelKey: "spending:tabContent.stageRecurringLabel",
    subKey: "spending:tabContent.stageRecurringSub",
    Icon: Icons.RefreshCw,
  },
] as const;

// No period in these links: insights shows the period shown on the tab, which
// the dashboard tabs and the insights page share.
const dashboardInsightHref = {
  where: "/insights?tab=spending&stage=where",
  changed: "/insights?tab=spending&stage=changed",
  when: "/insights?tab=spending&stage=when",
  recurring: "/insights?tab=spending&stage=recurring",
  cashflow: "/insights?tab=spending&stage=where#cashflow",
} satisfies Record<(typeof INSIGHT_STAGES)[number]["stage"] | "cashflow", string>;

function rangeToReportRequest(range: DateRange | undefined, timezone?: string | null) {
  const from = range?.from ?? new Date(new Date().getFullYear(), new Date().getMonth(), 1);
  const to = range?.to ?? new Date();
  return {
    startDate: localDateBoundaryToISOString(from, "start", timezone),
    endDate: localDateBoundaryToISOString(to, "end", timezone),
  };
}

function isSpendingDashboardPeriod(
  value: string | null | undefined,
): value is SpendingDashboardPeriod {
  return SPENDING_DASHBOARD_PERIODS.includes(value as SpendingDashboardPeriod);
}

function normalizeSpendingDashboardPeriod(
  value: string | null | undefined,
): SpendingDashboardPeriod {
  if (isSpendingDashboardPeriod(value)) return value;
  if (value === "5Y" || value === "ALL") return "1Y";
  return DEFAULT_INTERVAL;
}

function spendingIntervalData(code: SpendingDashboardPeriod, timezone?: string | null) {
  return {
    code,
    description: INTERVAL_DESCRIPTIONS[code],
    range: spendingPeriodRange(code, formatZonedDateKey(new Date(), timezone)),
  };
}

function selectionFromParams(
  params: URLSearchParams,
  persistedInterval: string,
  persistedMonth: string | null,
  shared: SpendingPeriodView | null,
  todayISO: string,
): SpendingSelection {
  const intervalParam = params.get("spendingInterval");
  const monthParam = params.get(SPENDING_MONTH_PARAM);
  const restoreCode = normalizeSpendingDashboardPeriod(intervalParam ?? persistedInterval);
  const customRange = spendingRangeFromParams(params);
  if (customRange) return { kind: "range", range: customRange, restoreCode };
  const year = parseCalendarYear(params.get(SPENDING_YEAR_PARAM), todayISO);
  if (year !== null) return { kind: "year", year, restoreCode };
  // Without URL params (a link's are applied once and then removed), follow the
  // period last picked on any dashboard tab or the insights page.
  if (intervalParam === null && monthParam === null && shared) {
    if (shared.kind === "period") return { kind: "period", code: shared.code };
    if (shared.kind === "month") return { kind: "month", monthKey: shared.monthKey, restoreCode };
    if (shared.kind === "year") return { kind: "year", year: shared.year, restoreCode };
    return {
      kind: "range",
      range: shared.range,
      restoreCode,
      ...(shared.preset ? { preset: shared.preset } : {}),
      ...(shared.presetWindow ? { presetWindow: shared.presetWindow } : {}),
    };
  }
  const monthKey = monthParam ?? (intervalParam === null ? persistedMonth : null);
  if (monthKey && parseMonthKey(monthKey)) return { kind: "month", monthKey, restoreCode };
  return { kind: "period", code: restoreCode };
}

function budgetMonthStateForSelection(
  selection: SpendingSelection,
  currentMonthKey: string,
): { monthKey: string; touched: boolean } {
  if (selection.kind === "period" && selection.code === "LAST_MONTH") {
    return { monthKey: addMonthsToMonthKey(currentMonthKey, -1), touched: true };
  }
  if (selection.kind === "month" && selection.monthKey <= currentMonthKey) {
    return { monthKey: selection.monthKey, touched: true };
  }
  return { monthKey: currentMonthKey, touched: false };
}

function budgetSelectionSyncKey(selection: SpendingSelection, currentMonthKey: string): string {
  if (selection.kind === "year") return `year:${selection.year}`;
  if (selection.kind === "month") return `month:${selection.monthKey}`;
  if (selection.kind === "range") {
    return `range:${formatDateISO(selection.range.from)}:${formatDateISO(selection.range.to)}`;
  }
  if (selection.code === "LAST_MONTH") return `period:${selection.code}:${currentMonthKey}`;
  return `period:${selection.code}`;
}

function selectionData(
  selection: SpendingSelection,
  formatting: Pick<FormattingApi, "formatCalendarDate" | "formatCalendarDateRange">,
  timezone?: string | null,
) {
  if (selection.kind === "year") {
    return { range: yearRange(selection.year), description: yearLabel(selection.year, formatting) };
  }
  if (selection.kind === "month") {
    return {
      range: monthRange(selection.monthKey),
      description: monthLabel(selection.monthKey, formatting),
    };
  }

  if (selection.kind === "range") {
    const { from, to } = selection.range;
    if (selection.presetWindow)
      return {
        range: selection.range,
        description: formatting.formatCalendarDateRange(localDateParts(from), localDateParts(to), {
          month: "short",
          day: "numeric",
          year: "numeric",
        }),
      };
    const format = (date: Date) =>
      formatting.formatCalendarDate(localDateParts(date), {
        month: "short",
        day: "numeric",
        year: "numeric",
      });
    return {
      range: selection.range,
      description: `${format(from)} – ${format(to)}`,
    };
  }

  const interval = spendingIntervalData(selection.code, timezone);
  return {
    range: interval.range,
    description: interval.description,
  };
}

function previousFullMonthRange(range: DateRange): DateRange | undefined {
  if (!range.from) return undefined;
  const start = localDateParts(range.from);
  const priorMonth = addCalendarMonths({ year: start.year, month: start.month, day: 1 }, -1);
  return monthRange(monthKeyFromParts(priorMonth));
}

/**
 * This month so far against the same days of last month, as Insights compares it. A
 * day past the end of last month stops at its end; a month ended compares in full.
 */
function previousMonthToDateRange(range: DateRange): DateRange | undefined {
  if (!range.from || !range.to) return undefined;
  const start = localDateParts(range.from);
  const end = localDateParts(range.to);
  const priorStart = addCalendarMonths({ year: start.year, month: start.month, day: 1 }, -1);
  const priorLastDay = daysInCalendarMonth(priorStart.year, priorStart.month);
  const monthEnded = end.day === daysInCalendarMonth(end.year, end.month);
  return {
    from: localDateFromParts(priorStart),
    to: localDateFromParts({
      ...priorStart,
      day: monthEnded ? priorLastDay : Math.min(end.day, priorLastDay),
    }),
  };
}

function usesCalendarMonthComparison(selection: SpendingSelection) {
  return (
    selection.kind === "month" || (selection.kind === "period" && selection.code === "LAST_MONTH")
  );
}

function priorRange(
  range: DateRange | undefined,
  selection?: SpendingSelection,
  todayISO?: string,
): DateRange | undefined {
  if (!range?.from || !range?.to) return undefined;
  if (selection?.kind === "range" && selection.presetWindow?.alignment === "calendar" && todayISO) {
    const prior = stepDashboardPeriod(
      { ...rangePick(selection.range), presetWindow: selection.presetWindow },
      -1,
      todayISO,
    );
    const view = prior ? spendingViewForPick(prior, todayISO) : null;
    if (view?.kind === "range") return view.range;
  }
  if (selection?.kind === "year") return yearRange(selection.year - 1);
  if (selection && usesCalendarMonthComparison(selection)) {
    return previousFullMonthRange(range);
  }
  if (selection?.kind === "period" && selection.code === "MTD") {
    return previousMonthToDateRange(range);
  }
  const start = localDateParts(range.from);
  const end = localDateParts(range.to);
  const days = calendarDaysBetweenInclusive(start, end);
  if (days <= 0) return undefined;
  const priorEnd = addCalendarDays(start, -1);
  const priorStart = addCalendarDays(priorEnd, -(days - 1));
  return {
    from: localDateFromParts(priorStart),
    to: localDateFromParts(priorEnd),
  };
}

/**
 * Map a spending-chart bar `key` to the [from, to] date range it covers, so a
 * bar click can deep-link into the Transactions list for that period. The key
 * shape depends on granularity (see the barData builder): `YYYY-MM-DD` for the
 * day/week start, `YYYY-MM` for a month.
 */
function barKeyToRange(
  key: string,
  granularity: "day" | "week" | "month",
): { from: string; to: string } {
  if (granularity === "day") return { from: key, to: key };
  if (granularity === "week") {
    const [y, m, d] = key.split("-").map(Number);
    return { from: key, to: formatDateISO(new Date(y, m - 1, d + 6)) };
  }
  const [y, m] = key.split("-").map(Number);
  // Day 0 of the next month resolves to the last day of this month.
  const lastDay = new Date(y, m, 0).getDate();
  return { from: `${key}-01`, to: `${key}-${String(lastDay).padStart(2, "0")}` };
}

interface SpendingTabContentProps {
  compareEnabled?: boolean;
}

export default function SpendingTabContent({ compareEnabled = false }: SpendingTabContentProps) {
  const dateFormatting = useDateFormatting();
  const formatting = useAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  const { settings } = useSettingsContext();
  const baseCurrency = settings?.baseCurrency ?? "USD";
  const appTimezone = settings?.timezone ?? undefined;
  const navigate = useNavigate();
  const {
    accountIds: spendingAccountIds,
    excludedCategoryIds,
    isLoading: spendingSettingsLoading,
  } = useSpendingSettings();

  const [searchParams, setSearchParams] = useSearchParams();
  // A link such as `/dashboard?tab=spending&spendingInterval=3M` opens on that
  // period: it is applied once as the shared pick and then removed from the URL,
  // so back/forward never revives a stale period. Without a link, the tab
  // follows the shared pick, then the persisted preference, then DEFAULT_INTERVAL.
  // The "spendingInterval" prefix avoids colliding with other dashboard tabs.
  const [persistedInterval, setPersistedInterval] = usePersistentState<string>(
    SPENDING_INTERVAL_STORAGE_KEY,
    DEFAULT_INTERVAL,
  );
  // Kept in step so the insights page falls back to the same preset.
  const [, setPersistedInsightPeriod] = usePersistentState<string | null>(
    INSIGHTS_PERIOD_STORAGE_KEY,
    null,
  );
  const [persistedMonth, setPersistedMonth] = usePersistentState<string | null>(
    SPENDING_MONTH_STORAGE_KEY,
    null,
  );
  const [sharedPick, setSharedPick] = usePersistentState<DashboardPeriodPick | null>(
    DASHBOARD_PERIOD_STORAGE_KEY,
    null,
  );
  const [, setPortfolioPreset] = usePersistentState<string>(DASHBOARD_INTERVAL_STORAGE_KEY, "3M");
  const todayISO = formatZonedDateKey(new Date(), appTimezone);
  const sharedView = useMemo(
    () => (sharedPick ? spendingViewForPick(sharedPick, todayISO) : null),
    [sharedPick, todayISO],
  );
  const selection = useMemo(
    () =>
      selectionFromParams(searchParams, persistedInterval, persistedMonth, sharedView, todayISO),
    [searchParams, persistedInterval, persistedMonth, sharedView, todayISO],
  );
  const shareSpendingPeriod = (code: SpendingDashboardPeriod) => {
    setSharedPick({ kind: "spending", code });
    setPortfolioPreset(portfolioPresetForSpendingPeriod(code));
  };
  const selectedPeriod =
    selection.kind === "period"
      ? selection.code
      : selection.kind === "range" && isSpendingDashboardPeriod(selection.preset?.code)
        ? selection.preset.code
        : null;
  const customMonth = selection.kind === "month" ? selection.monthKey : null;
  const customRange = selection.kind === "range" ? selection.range : undefined;
  const customYear = selection.kind === "year" ? selection.year : null;
  const restoreCode =
    selectedPeriod ?? (selection.kind === "period" ? selection.code : selection.restoreCode);
  const { range: dateRange, description: selectedIntervalDescription } = useMemo(
    () => selectionData(selection, dateFormatting, appTimezone),
    [selection, dateFormatting, appTimezone],
  );
  const theme: Palette = SPENDING_THEME;

  const [whereItWentView, setWhereItWentView] = usePersistentState<"list" | "map">(
    "spending-where-view",
    "list",
  );

  const reportReq = useMemo(
    () => rangeToReportRequest(dateRange, appTimezone),
    [dateRange, appTimezone],
  );
  // `priorRange` returns undefined for invalid / zero-span ranges; in that
  // case feeding it back through `rangeToReportRequest` produces the
  // current-month default, which would make priorReport identical to
  // currentReport (priorSpending == totalSpending) and surface a misleading
  // "About the same as prior period" delta line. Track whether we actually
  // have a prior window and gate the query on it.
  const priorRangeForReport = useMemo(
    () => priorRange(dateRange, selection, todayISO),
    [dateRange, selection, todayISO],
  );
  const priorReportReq = useMemo(
    () =>
      priorRangeForReport ? rangeToReportRequest(priorRangeForReport, appTimezone) : reportReq,
    [priorRangeForReport, reportReq, appTimezone],
  );
  const comparisonAvailable =
    !!dateRange?.from && !!dateRange.to && !!priorRangeForReport?.from && !!priorRangeForReport.to;
  const showComparison = compareEnabled && comparisonAvailable;

  const {
    data: report,
    isLoading,
    isError: reportErrored,
    refetch: refetchReport,
  } = useSpendingReport(reportReq);
  const {
    data: priorReport,
    isLoading: isPriorLoading,
    isError: priorReportErrored,
    refetch: refetchPriorReport,
  } = useSpendingReport(priorReportReq, /* enabled */ priorRangeForReport !== undefined);
  const { data: activities = [], isError: activitiesErrored } = useCashActivities({
    startDate: reportReq.startDate,
    endDate: reportReq.endDate,
  });
  const taxonomy = useTaxonomy(SPENDING_TAXONOMY);
  // Hint count: only excluded ids that still exist in the taxonomy (stale ids
  // keep filtering backend-side but shouldn't inflate the hint).
  const excludedCategoryCount = useMemo(() => {
    if (excludedCategoryIds.length === 0) return 0;
    const liveIds = new Set((taxonomy.data?.categories ?? []).map((c) => c.id));
    return excludedCategoryIds.filter((id) => liveIds.has(id)).length;
  }, [excludedCategoryIds, taxonomy.data?.categories]);
  const { data: budget, isError: budgetErrored } = useBudget();
  const todayParts = useMemo(() => getZonedDateParts(new Date(), appTimezone), [appTimezone]);
  const currentBudgetMonthKey = useMemo(() => monthKeyFromParts(todayParts), [todayParts]);
  const budgetSyncKey = useMemo(
    () => budgetSelectionSyncKey(selection, currentBudgetMonthKey),
    [selection, currentBudgetMonthKey],
  );
  const lastBudgetSyncKey = useRef(budgetSyncKey);
  const [budgetMonthKey, setBudgetMonthKey] = useState(() => {
    return budgetMonthStateForSelection(selection, currentBudgetMonthKey).monthKey;
  });
  const [budgetMonthTouched, setBudgetMonthTouched] = useState(() => {
    return budgetMonthStateForSelection(selection, currentBudgetMonthKey).touched;
  });
  useEffect(() => {
    if (lastBudgetSyncKey.current === budgetSyncKey) return;
    lastBudgetSyncKey.current = budgetSyncKey;
    const next = budgetMonthStateForSelection(selection, currentBudgetMonthKey);
    setBudgetMonthKey(next.monthKey);
    setBudgetMonthTouched(next.touched);
  }, [budgetSyncKey, currentBudgetMonthKey, selection]);
  useEffect(() => {
    setBudgetMonthKey((monthKey) => {
      if (!budgetMonthTouched) return currentBudgetMonthKey;
      return monthKey > currentBudgetMonthKey ? currentBudgetMonthKey : monthKey;
    });
  }, [budgetMonthTouched, currentBudgetMonthKey]);
  const { data: budgetCardBudget, isError: budgetCardBudgetErrored } = useBudget(budgetMonthKey);
  const { accounts = [] } = useAccounts({ filterActive: false });
  const { data: categorizationRules = [], isLoading: categorizationRulesLoading } =
    useCategorizationRules();
  const { data: toReviewCount = 0 } = useToReviewCount(reportReq.startDate, reportReq.endDate);
  // Aggregated error state for the headline banner. Activities / budget
  // failures degrade more silently than report (their absence shows up as
  // a flat treemap or hidden chips), but the user deserves a signal.
  const dataErrored =
    reportErrored || activitiesErrored || budgetErrored || budgetCardBudgetErrored;
  const hasNoIncludedAccounts = !spendingSettingsLoading && spendingAccountIds.length === 0;

  const budgetMonthRange = useMemo(() => {
    const month = parseMonthKey(budgetMonthKey) ?? todayParts;
    const start = { year: month.year, month: month.month, day: 1 };
    const end =
      budgetMonthKey === currentBudgetMonthKey
        ? todayParts
        : { ...month, day: daysInCalendarMonth(month.year, month.month) };
    return { from: localDateFromParts(start), to: localDateFromParts(end) };
  }, [budgetMonthKey, currentBudgetMonthKey, todayParts]);
  const monthReportReq = useMemo(
    () => rangeToReportRequest(budgetMonthRange, appTimezone),
    [budgetMonthRange, appTimezone],
  );
  const { data: monthReport } = useSpendingReport(monthReportReq);
  const budgetMonthActivityRange = useMemo(
    () => ({
      from: formatDateISO(budgetMonthRange.from),
      to: formatDateISO(budgetMonthRange.to),
    }),
    [budgetMonthRange],
  );
  const shiftBudgetMonth = (months: number) => {
    setBudgetMonthTouched(true);
    setBudgetMonthKey((monthKey) => {
      const next = addMonthsToMonthKey(monthKey, months);
      return next > currentBudgetMonthKey ? currentBudgetMonthKey : next;
    });
  };

  const historyReportReq = useMemo(() => {
    const month = parseMonthKey(budgetMonthKey) ?? todayParts;
    const monthStart = { year: month.year, month: month.month, day: 1 };
    const historyStart = addCalendarMonths(monthStart, -3);
    const historyEndMonth = addCalendarMonths(monthStart, -1);
    const historyEnd = {
      ...historyEndMonth,
      day: daysInCalendarMonth(historyEndMonth.year, historyEndMonth.month),
    };
    return {
      startDate: zonedCalendarDateBoundaryToDate(historyStart, "start", appTimezone).toISOString(),
      endDate: zonedCalendarDateBoundaryToDate(historyEnd, "end", appTimezone).toISOString(),
    };
  }, [budgetMonthKey, appTimezone, todayParts]);
  const { data: historyReport } = useSpendingReport(historyReportReq);

  const historicalDailyAvg = useMemo(() => {
    const total = historyReport?.current.outflow ?? 0;
    if (total <= 0) return 0;
    const month = parseMonthKey(budgetMonthKey) ?? todayParts;
    const monthStart = { year: month.year, month: month.month, day: 1 };
    const start = addCalendarMonths(monthStart, -3);
    const endMonth = addCalendarMonths(monthStart, -1);
    const end = { ...endMonth, day: daysInCalendarMonth(endMonth.year, endMonth.month) };
    const days = Math.max(1, calendarDaysBetweenInclusive(start, end));
    return total / days;
  }, [historyReport, budgetMonthKey, todayParts]);

  // Always render in the user's base currency. The backend FX-converts every
  // activity in `report` to base at period end, so labeling by the first
  // activity's currency (the pre-FX behavior) would mislabel multi-currency
  // accounts. Single-currency users see the same number either way.
  const currency = baseCurrency;
  // "Where it went" deep-links carry the selected period (interval or month)
  // so the activities spending tab opens pre-filtered to the same range.
  const activityHrefFor = useCallback(
    (id: string) =>
      spendingActivityHref(id, {
        savingsHref: dashboardInsightHref.cashflow,
        startDate: dateRange?.from ? formatDateISO(dateRange.from) : undefined,
        endDate: dateRange?.to ? formatDateISO(dateRange.to) : undefined,
      }),
    [dateRange],
  );
  // The same period as the count.
  const toReviewHref = buildCashflowUrl({
    status: "to_review",
    startDate: dateRange?.from ? formatDateISO(dateRange.from) : undefined,
    endDate: dateRange?.to ? formatDateISO(dateRange.to) : undefined,
  });
  const accountTypeById = useMemo(
    () => new Map(accounts.map((account) => [account.id, account.accountType])),
    [accounts],
  );

  const totalSpending = report?.current.outflow ?? 0;
  const totalSaved = report?.current.saved ?? 0;
  const priorSpending = priorReport?.current.outflow ?? 0;
  const delta = totalSpending - priorSpending;
  // `deltaPct` is a RATIO (0.2 == 20%) used for thresholds; convert to
  // percentage on render. `displayDeltaPct` is the same ratio but null'd out
  // when prior is too small to make the percentage meaningful — that gating
  // is only for *display*, not for fact-detection (e.g. "spending doubled"
  // is interesting even when prior was $50 — the insight should still fire,
  // even if we choose not to render the eye-popping % delta).
  const deltaPct = priorSpending > 0 ? delta / priorSpending : 0;
  const priorIsMeaningful = priorSpending >= Math.max(100, totalSpending * 0.02);
  const displayDeltaPct = priorIsMeaningful ? deltaPct : null;
  const maxPickerMonth = useMemo(
    () => addMonthsToMonthKey(currentBudgetMonthKey, -1),
    [currentBudgetMonthKey],
  );

  const handleIntervalSelect = (code: SpendingDashboardPeriod) => {
    setPersistedInterval(code);
    setPersistedMonth(null);
    setPersistedInsightPeriod(code);
    shareSpendingPeriod(code);
    if (code === "LAST_MONTH") {
      setBudgetMonthKey(addMonthsToMonthKey(currentBudgetMonthKey, -1));
      setBudgetMonthTouched(true);
    } else {
      setBudgetMonthKey(currentBudgetMonthKey);
      setBudgetMonthTouched(false);
    }
  };

  const handleCustomMonthSelect = (monthKey: string | null) => {
    setPersistedMonth(monthKey);
    if (monthKey) setSharedPick({ kind: "month", monthKey });
    else shareSpendingPeriod(restoreCode);
    if (monthKey && monthKey <= currentBudgetMonthKey) {
      setBudgetMonthKey(monthKey);
      setBudgetMonthTouched(true);
    } else {
      setBudgetMonthKey(currentBudgetMonthKey);
      setBudgetMonthTouched(false);
    }
  };

  const handleCustomRangeSelect = (range: DateRange | undefined) => {
    if (range && (!range.from || !range.to)) return;
    setPersistedMonth(null);
    if (range?.from && range.to) setSharedPick(rangePick({ from: range.from, to: range.to }));
    else if (selection.kind === "range" && selection.presetWindow)
      setSharedPick(selection.presetWindow.preset);
    else shareSpendingPeriod(restoreCode);
    setBudgetMonthKey(currentBudgetMonthKey);
    setBudgetMonthTouched(false);
  };

  const handleCustomYearSelect = (year: number | null) => {
    if (year !== null && parseCalendarYear(year, todayISO) === null) return;
    setPersistedMonth(null);
    if (year !== null) {
      setPersistedInterval(restoreCode);
      setPersistedInsightPeriod(restoreCode);
      setSharedPick({ kind: "year", year });
    } else shareSpendingPeriod(restoreCode);
    setBudgetMonthKey(currentBudgetMonthKey);
    setBudgetMonthTouched(false);
  };
  const navigationPick: DashboardPeriodPick =
    customYear !== null
      ? { kind: "year", year: customYear }
      : customMonth
        ? { kind: "month", monthKey: customMonth }
        : selection.kind === "range"
          ? selection.presetWindow
            ? { ...rangePick(selection.range), presetWindow: selection.presetWindow }
            : (selection.preset ?? rangePick(selection.range))
          : { kind: "spending", code: selection.kind === "period" ? selection.code : restoreCode };
  const periodNavigation = {
    label: selectedIntervalDescription.startsWith("spending:")
      ? t(selectedIntervalDescription)
      : selectedIntervalDescription,
    previousDisabled: !stepDashboardPeriod(navigationPick, -1, todayISO),
    nextDisabled: !stepDashboardPeriod(navigationPick, 1, todayISO),
    onStep: (direction: -1 | 1) => {
      const next = stepDashboardPeriod(navigationPick, direction, todayISO);
      if (!next) return;
      if (next?.kind === "year") handleCustomYearSelect(next.year);
      else if (next.kind === "month") handleCustomMonthSelect(next.monthKey);
      else if (next.kind === "spending") handleIntervalSelect(next.code);
      else {
        if (selection.kind === "period") {
          setPersistedInterval(selection.code);
          setPersistedInsightPeriod(selection.code);
          setPortfolioPreset(portfolioPresetForSpendingPeriod(selection.code));
        }
        setPersistedMonth(null);
        setSharedPick(next);
        setBudgetMonthKey(currentBudgetMonthKey);
        setBudgetMonthTouched(false);
      }
    },
  };

  // Apply a period named in the URL once, then drop it from the URL.
  useEffect(() => {
    const linked = [
      "spendingInterval",
      SPENDING_MONTH_PARAM,
      SPENDING_YEAR_PARAM,
      SPENDING_RANGE_FROM_PARAM,
      SPENDING_RANGE_TO_PARAM,
    ].filter((param) => searchParams.has(param));
    if (linked.length === 0) return;
    const invalidYearOnly =
      linked.length === 1 &&
      linked[0] === SPENDING_YEAR_PARAM &&
      parseCalendarYear(searchParams.get(SPENDING_YEAR_PARAM), todayISO) === null;
    if (!invalidYearOnly) {
      if (selection.kind === "period") handleIntervalSelect(selection.code);
      else {
        setPersistedInterval(selection.restoreCode);
        setPersistedInsightPeriod(selection.restoreCode);
        if (selection.kind === "month") handleCustomMonthSelect(selection.monthKey);
        else if (selection.kind === "year") handleCustomYearSelect(selection.year);
        else handleCustomRangeSelect(selection.range);
      }
    }
    setSearchParams(
      (prev) => {
        const p = new URLSearchParams(prev);
        for (const param of linked) p.delete(param);
        return p;
      },
      { replace: true },
    );
    // Runs only when the URL changes; the handlers read the selection it produced.
    // oxlint-disable-next-line react/exhaustive-deps
  }, [searchParams]);

  const granularity: "day" | "week" | "month" = useMemo(() => {
    if (selection.kind === "year") return "month";
    if (selection.kind === "month") return "day";
    if (selection.kind === "range") {
      const code = selection.preset?.code;
      if (code)
        return code === "3M" || code === "6M"
          ? "week"
          : code === "1Y" || code === "5Y" || code === "YTD"
            ? "month"
            : "day";
      const days = calendarDaysBetweenInclusive(
        localDateParts(selection.range.from),
        localDateParts(selection.range.to),
      );
      return days <= 45 ? "day" : days <= 180 ? "week" : "month";
    }
    switch (selection.code) {
      case "1W":
      case "MTD":
      case "LAST_MONTH":
        return "day";
      case "3M":
      case "6M":
        return "week";
      default:
        return "month";
    }
  }, [selection]);

  const { barData, avgValue, avgLabel } = useMemo(() => {
    const buckets = report?.byDay ?? [];
    if (buckets.length === 0)
      return { barData: [], avgValue: 0, avgLabel: t("spending:tabContent.avg") };
    const sorted = buckets.slice().sort((a, b) => a.date.localeCompare(b.date));
    const todayParts = getZonedDateParts(new Date(), appTimezone);
    const todayKey = formatZonedDateKey(new Date(), appTimezone);
    const monthLabels = [
      "Jan",
      "Feb",
      "Mar",
      "Apr",
      "May",
      "Jun",
      "Jul",
      "Aug",
      "Sep",
      "Oct",
      "Nov",
      "Dec",
    ];

    const groups = new Map<
      string,
      { key: string; label: string; sortKey: string; value: number; future: boolean }
    >();
    for (const b of sorted) {
      const [yStr, mStr, dStr] = b.date.split("-");
      const year = parseInt(yStr, 10);
      const month = parseInt(mStr, 10);
      const day = parseInt(dStr, 10);
      const date = new Date(year, month - 1, day);

      let key: string;
      let label: string;
      let sortKey: string;
      if (granularity === "day") {
        key = b.date;
        label = day === 1 ? `${monthLabels[month - 1]} 1` : String(day);
        sortKey = b.date;
      } else if (granularity === "week") {
        const weekday = (date.getDay() + 6) % 7;
        const monday = new Date(date);
        monday.setDate(date.getDate() - weekday);
        key = formatDateISO(monday);
        label = `${monthLabels[monday.getMonth()]} ${monday.getDate()}`;
        sortKey = key;
      } else {
        key = `${year}-${mStr}`;
        label =
          year !== todayParts.year
            ? `${monthLabels[month - 1]} '${String(year).slice(2)}`
            : monthLabels[month - 1];
        sortKey = `${yStr}-${mStr}`;
      }

      const future = b.date > todayKey;
      const e =
        groups.get(key) ??
        ({ key, label, sortKey, value: 0, future } as {
          key: string;
          label: string;
          sortKey: string;
          value: number;
          future: boolean;
        });
      e.value += b.outflow;
      if (!future) e.future = false;
      groups.set(key, e);
    }
    let data = Array.from(groups.values()).sort((a, b) => a.sortKey.localeCompare(b.sortKey));

    if (granularity === "day" && dateRange?.from && dateRange?.to) {
      const padded = new Map(data.map((d) => [d.key, d]));
      const cursor = new Date(
        dateRange.from.getFullYear(),
        dateRange.from.getMonth(),
        dateRange.from.getDate(),
      );
      const end = new Date(
        dateRange.to.getFullYear(),
        dateRange.to.getMonth(),
        dateRange.to.getDate(),
      );
      while (cursor <= end) {
        const key = formatDateISO(cursor);
        if (!padded.has(key)) {
          const day = cursor.getDate();
          const month = cursor.getMonth();
          padded.set(key, {
            key,
            label: day === 1 ? `${monthLabels[month]} 1` : String(day),
            sortKey: key,
            value: 0,
            future: key > todayKey,
          });
        }
        cursor.setDate(cursor.getDate() + 1);
      }
      data = Array.from(padded.values()).sort((a, b) => a.sortKey.localeCompare(b.sortKey));
    }

    const observed = data.filter((d) => d.value > 0);
    const avg =
      observed.length > 0 ? observed.reduce((s, d) => s + d.value, 0) / observed.length : 0;
    const labelByGranularity =
      granularity === "day"
        ? t("spending:tabContent.dailyAvg")
        : granularity === "week"
          ? t("spending:tabContent.weeklyAvg")
          : t("spending:tabContent.monthlyAvg");
    return { barData: data, avgValue: avg, avgLabel: labelByGranularity };
  }, [report?.byDay, granularity, dateRange, appTimezone, t]);

  const chartData = useMemo<ComparisonChartRow[]>(() => {
    if (!showComparison)
      return barData.map((entry, position) => ({ ...entry, position, priorValue: null }));
    const current = comparisonBuckets(report?.byDay ?? [], dateRange, granularity, todayISO);
    const prior = comparisonBuckets(
      priorReport?.byDay ?? [],
      priorRangeForReport,
      granularity,
      todayISO,
    );
    return Array.from({ length: Math.max(current.length, prior.length) }, (_, index) => ({
      position: index,
      key: current[index]?.key ?? prior[index]?.key ?? String(index),
      label: numberFormatting.formatDecimal(index + 1),
      value: current[index] && !current[index].future ? current[index].value : null,
      future: current[index]?.future ?? true,
      from: current[index]?.from,
      to: current[index]?.to,
      priorValue: prior[index] && !prior[index].future ? prior[index].value : null,
      priorFrom: prior[index]?.from,
      priorTo: prior[index]?.to,
    }));
  }, [
    showComparison,
    barData,
    report?.byDay,
    priorReport?.byDay,
    dateRange,
    priorRangeForReport,
    granularity,
    todayISO,
    numberFormatting,
  ]);

  // Dragging across bars picks the period from the first bar's start to the last bar's
  // end, kept inside the period shown.
  const barRangeSelection = useChartRangeSelection((start, end) => {
    const bucketOf = (entry: ComparisonChartRow) =>
      entry.from && entry.to
        ? { from: entry.from, to: entry.to }
        : barKeyToRange(entry.key, granularity);
    // A row that only the prior period reaches has no dates in the selected period.
    const rows = chartData.slice(start, end + 1).filter((row) => !showComparison || row.from);
    const first = rows[0];
    const last = rows.at(-1);
    if (!first || !last) return;
    const rangeStart = dateRange?.from ? formatDateISO(dateRange.from) : undefined;
    const rangeEnd = dateRange?.to ? formatDateISO(dateRange.to) : undefined;
    let from = bucketOf(first).from;
    let to = bucketOf(last).to;
    if (rangeStart && from < rangeStart) from = rangeStart;
    if (rangeEnd && to > rangeEnd) to = rangeEnd;
    if (to > todayISO) to = todayISO;
    if (from <= to) handleCustomRangeSelect({ from: parseLocalDate(from), to: parseLocalDate(to) });
  });

  const comparisonLabels = useMemo(() => {
    const label = (range: DateRange | undefined) =>
      range?.from && range.to
        ? dateFormatting.formatCalendarDateRange(
            localDateParts(range.from),
            localDateParts(range.to),
            { month: "short", day: "numeric", year: "numeric" },
          )
        : "";
    return { current: label(dateRange), prior: label(priorRangeForReport) };
  }, [dateFormatting, dateRange, priorRangeForReport]);

  const comparisonBucketLabel = (from?: string, to?: string) => {
    if (!from || !to) return "—";
    return dateFormatting.formatCalendarDateRange(from, to, {
      month: "short",
      day: "numeric",
      year: "numeric",
    });
  };

  const categoriesMeta = useMemo(() => {
    const meta = new Map<
      string,
      { name: string; color: string | null; icon: string | null; parentId: string | null }
    >();
    (taxonomy.data?.categories ?? []).forEach((c: TaxonomyCategory) => {
      meta.set(c.id, {
        name: getCategoryLabel(t, c.taxonomyId, c.id, c.name),
        color: c.color ?? null,
        icon: c.icon ?? null,
        parentId: c.parentId ?? null,
      });
    });
    return meta;
  }, [taxonomy.data?.categories, t]);

  const categoryRows = useMemo(() => {
    if (!report) return [];
    return buildWhereItWentRows({
      spendingBreakdown: report.spendingBreakdown,
      priorSpendingBreakdown: priorReport?.spendingBreakdown ?? [],
      categoriesMeta,
      totalSaved,
      priorSaved: priorReport?.current.saved ?? 0,
      uncategorizedLabel: t("spending:insightsPage.uncategorized"),
      savingsLabel: t("spending:cashFlow.saving"),
    });
  }, [report, priorReport, categoriesMeta, t, totalSaved]);

  const insights = useMemo(() => {
    const items: {
      icon: string;
      title: React.ReactNode;
      sub: React.ReactNode;
      action?: React.ReactNode;
    }[] = [];
    if (priorSpending > 0 && deltaPct > 0.2) {
      items.push({
        icon: "!",
        title: (
          <>
            {t("spending:tabContent.spendingAbovePrefix")}{" "}
            <span className="font-semibold">
              <ExpandablePercent
                value={deltaPct}
                digits={0}
                around={(pct) => t("spending:tabContent.pctAbove", { pct })}
              />
            </span>{" "}
            {t("spending:tabContent.thePriorPeriod")}
          </>
        ),
        sub: t("spending:tabContent.moreThan", {
          more: isBalanceHidden ? "••••" : formatting.formatAmount(delta, currency),
          prior: isBalanceHidden ? "••••" : formatting.formatAmount(priorSpending, currency),
        }),
      });
    }
    const uncategorized = categoryRows.find((c) => c.id === "__uncategorized__");
    if (uncategorized && uncategorized.txCount > 0) {
      const hasNoCategorizationRules =
        !categorizationRulesLoading && categorizationRules.length === 0;
      items.push({
        icon: "+",
        title: (
          <>
            <span className="font-semibold">
              {t("spending:tabContent.uncategorizedCount", { count: uncategorized.txCount })}
            </span>{" "}
            {t("spending:tabContent.totaling")}{" "}
            <PrivacyAmount value={uncategorized.amount} currency={currency} />.
          </>
        ),
        sub: t("spending:tabContent.categorizeToImprove"),
        action: (
          <Link
            to="/assistant"
            state={{
              aiPrompt: t("spending:tabContent.aiCategorizePrompt"),
            }}
            className="mt-1.5 inline-flex items-center gap-1 text-xs font-medium underline-offset-4 hover:underline"
            style={{ color: theme.deep }}
          >
            <Icons.Sparkles className="h-3 w-3" />
            {t("spending:tabContent.askAiCategorize")}
          </Link>
        ),
      });
      if (hasNoCategorizationRules) {
        items.push({
          icon: "!",
          title: (
            <>
              {t("spending:tabContent.noRulesSet")}{" "}
              <Link
                to="/settings/spending/rules"
                className="font-semibold underline-offset-4 hover:underline"
              >
                {t("spending:tabContent.createRules")}
              </Link>
            </>
          ),
          sub: t("spending:tabContent.automateMatching"),
        });
      }
    }
    return items;
  }, [
    deltaPct,
    delta,
    priorSpending,
    categoryRows,
    currency,
    isBalanceHidden,
    categorizationRules,
    categorizationRulesLoading,
    formatting,
    numberFormatting,
    theme.deep,
    t,
  ]);

  return (
    <div className="flex min-h-screen flex-col">
      {dataErrored && (
        <div className="border-warning-subtle-border bg-warning-subtle text-warning-subtle-foreground mx-4 mt-2 flex items-center justify-between gap-2 rounded-md border px-3 py-1.5 text-xs md:mx-6 lg:mx-8">
          <span>
            <span className="font-semibold">{t("spending:tabContent.loadError")}</span>{" "}
            {t("spending:insightsPage.showingZeros")}
          </span>
          <button
            type="button"
            onClick={() => void refetchReport()}
            className="text-foreground hover:underline"
          >
            {t("common:retry")}
          </button>
        </div>
      )}
      <div className="px-4 pt-2 pb-6 md:px-6 md:pb-2 lg:px-8">
        <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between sm:gap-8">
          <div>
            <div
              className="flex max-w-full flex-wrap items-center gap-x-1"
              data-testid="dashboard-period-header"
            >
              <div
                className="text-muted-foreground/80 text-2xs font-semibold tracking-[0.12em] uppercase"
                data-testid="dashboard-period-caption"
              >
                {t("spending:tabContent.spentLabel")}
                {selectedIntervalDescription
                  ? ` · ${selectedIntervalDescription.startsWith("spending:") ? t(selectedIntervalDescription) : selectedIntervalDescription}`
                  : ""}
                {excludedCategoryCount > 0 && (
                  <>
                    {" · "}
                    <Link
                      to="/settings/spending/categories"
                      className="hover:text-foreground hover:underline"
                    >
                      {t("spending:tabContent.excludedCategoriesHint", {
                        count: excludedCategoryCount,
                      })}
                    </Link>
                  </>
                )}
              </div>
              <PeriodNavigation navigation={periodNavigation} />
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Balance
                isLoading={isLoading}
                targetValue={totalSpending}
                currency={currency}
                displayCurrency={true}
              />
              <PrivacyToggle variant="ghost" />
            </div>
            <div className="text-md flex min-h-5 flex-wrap items-center gap-x-3">
              {isPriorLoading ? (
                <Skeleton className="mt-1 h-4 w-56" />
              ) : priorSpending > 0 ? (
                <SpendingDeltaLine
                  delta={delta}
                  currency={currency}
                  deltaPct={
                    displayDeltaPct !== null && Math.abs(displayDeltaPct) <= 5
                      ? displayDeltaPct
                      : null
                  }
                />
              ) : null}
            </div>
          </div>
          <CashFlowStrip
            income={report?.current.income ?? 0}
            spending={report?.current.outflow ?? 0}
            saving={report?.current.saved ?? 0}
            fromSavings={report?.current.fromSavings ?? 0}
            currency={currency}
            isLoading={isLoading}
            incomeHref={dashboardInsightHref.cashflow}
            spendingHref={dashboardInsightHref.cashflow}
            savingHref={dashboardInsightHref.cashflow}
          />
        </div>
      </div>

      <div
        className="flex grow flex-col"
        style={{
          backgroundImage: `linear-gradient(to top, ${themeBg(theme, 0.3)}, ${themeBg(theme, 0.15)} 50%, transparent 100%)`,
        }}
      >
        {showComparison && (
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 pb-2 md:px-6 lg:px-8">
            <div className="text-muted-foreground flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1 text-xs">
              <span className="inline-flex items-center gap-1.5">
                <span
                  aria-hidden
                  className="size-2 shrink-0 rounded-sm"
                  style={{ backgroundColor: theme.deep }}
                />
                {comparisonLabels.current}
              </span>
              <span className="inline-flex items-center gap-1.5">
                <span
                  aria-hidden
                  className="bg-muted-foreground size-2 shrink-0 rounded-sm opacity-40"
                />
                {comparisonLabels.prior}
              </span>
              <span>
                {t(
                  `spending:tabContent.${granularity === "day" ? "comparisonDays" : granularity === "week" ? "comparisonWeeks" : "comparisonMonths"}`,
                )}
              </span>
            </div>
          </div>
        )}
        <div className="h-70 [&_.recharts-layer]:outline-none [&_.recharts-rectangle]:outline-none [&_.recharts-surface]:outline-none">
          {isLoading || (showComparison && isPriorLoading) ? (
            <div className="flex h-full items-center justify-center">
              <Skeleton className="h-full w-full" />
            </div>
          ) : showComparison && priorReportErrored ? (
            <div
              className="text-muted-foreground flex h-full flex-col items-center justify-center gap-2 text-sm"
              role="alert"
            >
              <p>{t("spending:tabContent.loadError")}</p>
              <button
                type="button"
                className="text-foreground underline underline-offset-4"
                onClick={() => void refetchPriorReport()}
              >
                {t("common:retry")}
              </button>
            </div>
          ) : chartData.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center">
              <Icons.CreditCard className="text-muted-foreground/30 mb-3 h-12 w-12" />
              <p className="text-muted-foreground text-sm">
                {t("spending:tabContent.noSpendingInPeriod")}
              </p>
            </div>
          ) : (
            <ResponsiveContainer width="100%" height="100%">
              <BarChart
                data={chartData}
                className="cursor-crosshair select-none"
                {...barRangeSelection.handlers}
                barGap={showComparison ? 2 : undefined}
                margin={{ top: 8, right: 24, left: 16, bottom: 8 }}
              >
                <defs>
                  <linearGradient id="spending-bar" x1="0" y1="0" x2="0" y2="1">
                    <stop offset="0%" stopColor={theme.deep} stopOpacity={0.95} />
                    <stop offset="100%" stopColor={theme.mid} stopOpacity={0.7} />
                  </linearGradient>
                </defs>
                {/* Bars are placed by position: labels such as "16" repeat across months, and
                    a comparison can hold one month as both a current and a prior bucket. */}
                <XAxis
                  dataKey="position"
                  tickFormatter={(position: number) => chartData[position]?.label ?? ""}
                  axisLine={false}
                  tickLine={false}
                  tick={{ fontSize: "0.6875rem", fill: "var(--muted-foreground)" }}
                  interval="preserveStartEnd"
                  minTickGap={granularity === "day" ? 8 : 16}
                />
                <Tooltip
                  cursor={{ fill: "var(--muted)", opacity: 0.3 }}
                  content={({ active, payload }) => {
                    if (!active || !payload?.length) return null;
                    const p = payload[0].payload as ComparisonChartRow;
                    return (
                      <div className="bg-background max-w-[calc(100vw-2rem)] rounded-md border px-3 py-2 text-xs shadow-sm">
                        {showComparison ? (
                          <div className="space-y-2">
                            <div className="text-muted-foreground">
                              {t(
                                `spending:tabContent.${granularity === "day" ? "comparisonDays" : granularity === "week" ? "comparisonWeeks" : "comparisonMonths"}`,
                              )}{" "}
                              · {p.label}
                            </div>
                            <div className="flex items-center justify-between gap-4">
                              <span className="flex min-w-0 items-center gap-1.5">
                                <span
                                  aria-hidden
                                  className="size-2 shrink-0 rounded-sm"
                                  style={{ backgroundColor: theme.deep }}
                                />
                                {p.from
                                  ? comparisonBucketLabel(p.from, p.to)
                                  : comparisonLabels.current}
                              </span>
                              <span className="shrink-0 font-medium tabular-nums">
                                {p.value === null || p.future ? (
                                  "—"
                                ) : (
                                  <PrivacyAmount value={p.value} currency={currency} />
                                )}
                              </span>
                            </div>
                            <div className="flex items-center justify-between gap-4">
                              <span className="flex min-w-0 items-center gap-1.5">
                                <span
                                  aria-hidden
                                  className="bg-muted-foreground size-2 shrink-0 rounded-sm opacity-40"
                                />
                                {p.priorFrom
                                  ? comparisonBucketLabel(p.priorFrom, p.priorTo)
                                  : comparisonLabels.prior}
                              </span>
                              <span className="shrink-0 font-medium tabular-nums">
                                {p.priorValue === null ? (
                                  "—"
                                ) : (
                                  <PrivacyAmount value={p.priorValue} currency={currency} />
                                )}
                              </span>
                            </div>
                            {p.value !== null && p.priorValue !== null && !p.future && (
                              <div className="border-border flex items-center justify-between gap-4 border-t pt-2">
                                <span className="text-muted-foreground">
                                  {t("spending:tabContent.comparisonDifference")}
                                </span>
                                <span className="font-medium tabular-nums">
                                  <PrivacyAmount
                                    value={p.value - p.priorValue}
                                    currency={currency}
                                  />
                                </span>
                              </div>
                            )}
                          </div>
                        ) : (
                          <>
                            <div className="text-muted-foreground">{p.key}</div>
                            <div className="text-foreground font-semibold tabular-nums">
                              {p.future || p.value === null ? (
                                "—"
                              ) : (
                                <PrivacyAmount value={p.value} currency={currency} />
                              )}
                            </div>
                          </>
                        )}
                        {!showComparison && avgValue > 0 && (
                          <div className="text-muted-foreground/70 mt-1 flex items-center gap-1.5 tabular-nums">
                            <span
                              aria-hidden
                              className="inline-block h-px w-3 border-t border-dashed border-current opacity-60"
                            />
                            <span>
                              {avgLabel} ·{" "}
                              {isBalanceHidden
                                ? "••••"
                                : formatting.formatCompactAmount(avgValue, currency)}
                            </span>
                          </div>
                        )}
                      </div>
                    );
                  }}
                />
                {barRangeSelection.selection && (
                  <ReferenceArea
                    x1={barRangeSelection.selection.start}
                    x2={barRangeSelection.selection.end}
                    fill="var(--foreground)"
                    fillOpacity={0.08}
                    stroke="var(--foreground)"
                    strokeOpacity={0.2}
                  />
                )}
                {!showComparison && avgValue > 0 && (
                  <ReferenceLine
                    y={avgValue}
                    stroke="var(--muted-foreground)"
                    strokeDasharray="3 3"
                    strokeOpacity={0.4}
                  />
                )}
                <Bar
                  dataKey="value"
                  name={comparisonLabels.current}
                  radius={[4, 4, 0, 0]}
                  maxBarSize={showComparison ? 20 : 28}
                  isAnimationActive={false}
                  onClick={(data: unknown) => {
                    if (barRangeSelection.consumeDrag()) return;
                    const entry = ((data as { payload?: ComparisonChartRow })?.payload ??
                      data) as ComparisonChartRow;
                    if (!entry || entry.future || entry.value === null || entry.value <= 0) return;
                    const bucket =
                      entry.from && entry.to
                        ? { from: entry.from, to: entry.to }
                        : barKeyToRange(entry.key, granularity);
                    const rangeStart = dateRange?.from
                      ? formatDateISO(dateRange.from)
                      : bucket.from;
                    const rangeEnd = dateRange?.to ? formatDateISO(dateRange.to) : bucket.to;
                    const from = bucket.from < rangeStart ? rangeStart : bucket.from;
                    const to = bucket.to > rangeEnd ? rangeEnd : bucket.to;
                    navigate(`/activities?tab=spending&from=${from}&to=${to}`);
                  }}
                >
                  {chartData.map((entry, i) => (
                    <Cell
                      key={`cell-${i}`}
                      fill={entry.future ? FUTURE_BAR : "url(#spending-bar)"}
                      opacity={entry.future ? 0.7 : 1}
                      style={{
                        cursor:
                          entry.future || entry.value === null || entry.value <= 0
                            ? "default"
                            : "pointer",
                      }}
                    />
                  ))}
                </Bar>
                {showComparison && (
                  <Bar
                    dataKey="priorValue"
                    name={comparisonLabels.prior}
                    fill="var(--muted-foreground)"
                    fillOpacity={0.4}
                    radius={[4, 4, 0, 0]}
                    maxBarSize={20}
                    isAnimationActive={false}
                    onClick={(data: unknown) => {
                      const entry = ((data as { payload?: ComparisonChartRow })?.payload ??
                        data) as ComparisonChartRow;
                      if (
                        !entry?.priorFrom ||
                        !entry.priorTo ||
                        entry.priorValue === null ||
                        entry.priorValue <= 0
                      )
                        return;
                      navigate(
                        `/activities?tab=spending&from=${entry.priorFrom}&to=${entry.priorTo}`,
                      );
                    }}
                  >
                    {chartData.map((entry, index) => (
                      <Cell
                        key={`prior-${index}`}
                        style={{
                          cursor:
                            entry.priorValue !== null && entry.priorValue > 0
                              ? "pointer"
                              : "default",
                        }}
                      />
                    ))}
                  </Bar>
                )}
              </BarChart>
            </ResponsiveContainer>
          )}
          <div className="flex w-full justify-center">
            <SpendingPeriodSelector
              className="pointer-events-auto relative z-20 w-full max-w-screen-sm sm:max-w-screen-md md:max-w-2xl lg:max-w-3xl"
              value={selectedPeriod}
              onValueChange={handleIntervalSelect}
              customMonth={customMonth}
              customRange={customRange}
              customYear={customYear}
              maxYear={Number(todayISO.slice(0, 4)) - 1}
              onCustomYearChange={handleCustomYearSelect}
              selectionLabel={
                customMonth || customYear !== null ? selectedIntervalDescription : undefined
              }
              maxMonth={maxPickerMonth}
              onCustomMonthChange={handleCustomMonthSelect}
              onCustomRangeChange={handleCustomRangeSelect}
              isLoading={isLoading}
            />
          </div>
        </div>

        {/* Two columns once the content area, not the window (the sidebar may be open),
            fits the main column beside the 24rem right column; below that the cards
            interleave in one column (order-*). */}
        <div className="@container grow px-4 pt-14 pb-[var(--mobile-nav-total-offset)] md:px-6 md:pt-12 md:pb-6 lg:px-10 lg:pt-14 lg:pb-8">
          {/* Phones clip every flex box sideways (globals.css), which cuts the cards' shadow. */}
          <div className="flex flex-col gap-6 overflow-visible! @min-[53rem]:grid @min-[53rem]:grid-cols-[minmax(0,2fr)_minmax(24rem,1fr)] @min-[53rem]:gap-12">
            <div className="contents @min-[53rem]:block @min-[53rem]:space-y-6">
              <DashboardCard
                title={t("spending:tabContent.whereItWent")}
                className="order-1 overflow-hidden @min-[53rem]:order-none"
                action={
                  <div className="flex items-center gap-3">
                    <SegmentedToggle
                      ariaLabel={t("spending:tabContent.whereItWentView")}
                      items={[
                        { value: "list", label: t("spending:tabContent.listView") },
                        { value: "map", label: t("spending:tabContent.mapView") },
                      ]}
                      value={whereItWentView}
                      onChange={(v) => setWhereItWentView(v as "list" | "map")}
                    />
                    <DashboardSectionLink to={dashboardInsightHref.where}>
                      {t("spending:tabContent.viewAll")}
                    </DashboardSectionLink>
                  </div>
                }
              >
                {isLoading ? (
                  <Skeleton className="h-65 w-full rounded-lg" />
                ) : whereItWentView === "map" ? (
                  <CategoryTreemapMono
                    rows={categoryRows}
                    total={totalSpending + totalSaved}
                    currency={currency}
                    themeColor={theme.deep}
                    hasNoIncludedAccounts={hasNoIncludedAccounts}
                    activityHrefFor={activityHrefFor}
                  />
                ) : (
                  <CategoryRankedBar
                    rows={categoryRows}
                    total={totalSpending + totalSaved}
                    currency={currency}
                    themeColor={theme.deep}
                    groupRows={budget?.computed.groupRows ?? []}
                    hasNoIncludedAccounts={hasNoIncludedAccounts}
                    activityHrefFor={activityHrefFor}
                  />
                )}
              </DashboardCard>

              <div className="order-3 @min-[53rem]:order-none">
                <RecentActivityCard
                  activities={activities}
                  accountTypeById={accountTypeById}
                  categoriesMeta={categoriesMeta}
                  toReviewCount={toReviewCount}
                  toReviewHref={toReviewHref}
                />
              </div>

              <div className="order-6 @min-[53rem]:order-none">
                <DashboardSectionHeader title={t("spending:tabContent.digDeeper")} />
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
                  {INSIGHT_STAGES.map((s) => (
                    <Link
                      key={s.stage}
                      to={dashboardInsightHref[s.stage]}
                      className="border-border/50 bg-background/30 hover:border-border hover:bg-background/60 group flex flex-col gap-3 rounded-lg border p-3.5 transition-colors"
                    >
                      <div className="flex items-center justify-between">
                        <s.Icon className="h-4 w-4" style={{ color: theme.deep }} />
                        <Icons.ArrowRight className="text-muted-foreground/40 group-hover:text-foreground h-3.5 w-3.5 transition-colors rtl:rotate-180" />
                      </div>
                      <div>
                        <div className="text-foreground text-sm font-medium">{t(s.labelKey)}</div>
                        <div className="text-muted-foreground/80 mt-0.5 text-xs leading-snug">
                          {t(s.subKey)}
                        </div>
                      </div>
                    </Link>
                  ))}
                </div>
              </div>
            </div>

            <div className="contents @min-[53rem]:block @min-[53rem]:space-y-6">
              <div className="order-2 @min-[53rem]:order-none">
                <BudgetLineChartCard
                  monthKey={budgetMonthKey}
                  today={todayParts}
                  isCurrentMonth={budgetMonthKey === currentBudgetMonthKey}
                  onPreviousMonth={() => shiftBudgetMonth(-1)}
                  onNextMonth={() => shiftBudgetMonth(1)}
                  canGoNextMonth={budgetMonthKey < currentBudgetMonthKey}
                  activityRange={budgetMonthActivityRange}
                  target={budgetCardBudget?.computed.totals.spendingPlanned ?? 0}
                  spent={monthReport?.current.outflow ?? 0}
                  currency={budgetCardBudget?.computed.currency ?? currency}
                  historicalDailyAvg={historicalDailyAvg}
                  allocations={
                    budgetCardBudget?.computed.groupRows.flatMap((row) => row.categories) ?? []
                  }
                  spendingBreakdown={monthReport?.spendingBreakdown ?? []}
                  categoriesMeta={categoriesMeta}
                  monthByDay={monthReport?.byDay ?? []}
                  historicalByDay={historyReport?.byDay ?? []}
                />
              </div>

              {insights.length > 0 && (
                <div className="border-border/40 bg-card/70 order-4 rounded-xl border p-4 backdrop-blur-xl md:p-5 @min-[53rem]:order-none">
                  <div className="mb-2 flex items-center gap-2">
                    <Icons.AlertCircle className="h-4 w-4 shrink-0" style={{ color: theme.deep }} />
                    <h3 className="text-foreground text-sm font-semibold">
                      {t("spending:tabContent.worthALook")}
                    </h3>
                    <span className="text-muted-foreground/70 ms-auto text-xs">
                      {t("spending:tabContent.signalCount", { count: insights.length })}
                    </span>
                  </div>
                  <div className="space-y-2.5">
                    {insights.map((ins, i) => (
                      <div key={i} className="flex gap-2 text-xs">
                        <span
                          className="w-4 shrink-0 text-base leading-none font-bold"
                          style={{
                            color: ins.icon === "!" ? "var(--status-warn)" : theme.deep,
                          }}
                        >
                          {ins.icon}
                        </span>
                        <div>
                          <div className="text-foreground">{ins.title}</div>
                          <div className="text-muted-foreground/80 mt-0.5">{ins.sub}</div>
                          {ins.action && <div>{ins.action}</div>}
                        </div>
                      </div>
                    ))}
                  </div>
                  <Link
                    to={dashboardInsightHref.changed}
                    className="text-muted-foreground hover:text-foreground ms-6 mt-3 inline-flex items-center gap-1 text-xs underline-offset-4 hover:underline"
                  >
                    {t("spending:tabContent.seeTrends")}
                    <Icons.ChevronRight className="h-3 w-3 rtl:rotate-180" />
                  </Link>
                </div>
              )}

              <div className="order-5 @min-[53rem]:order-none">
                <EventsCard
                  activities={activities}
                  accountTypeById={accountTypeById}
                  categoriesMeta={categoriesMeta}
                  eventSummaryEndDate={reportReq.endDate}
                  eventSummaryStartDate={reportReq.startDate}
                  periodEndDate={dateRange?.to ? formatDateISO(dateRange.to) : reportReq.endDate}
                  periodStartDate={
                    dateRange?.from ? formatDateISO(dateRange.from) : reportReq.startDate
                  }
                  theme={theme}
                />
              </div>

              <div className="order-6 @min-[53rem]:order-none">
                <ObligationsCard
                  theme={theme}
                  currency={currency}
                  periodEndDate={dateRange?.to ? formatDateISO(dateRange.to) : reportReq.endDate}
                />
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

// ─── small inline components ──────────────────────────────────────────────

function SegmentedToggle({
  items,
  value,
  onChange,
  ariaLabel,
}: {
  items: { value: string; label: string }[];
  value: string;
  onChange: (v: string) => void;
  /** A11y label for the group — without this, screen readers announce two
   *  unrelated buttons instead of a single logical control. */
  ariaLabel?: string;
}) {
  return (
    <div
      role="group"
      aria-label={ariaLabel}
      className="bg-card/40 border-border/60 inline-flex max-w-full items-center gap-0.5 rounded-full border p-0.5"
    >
      {items.map((it) => {
        const active = it.value === value;
        return (
          <button
            key={it.value}
            type="button"
            onClick={() => onChange(it.value)}
            aria-pressed={active}
            className={cn(
              "text-2xs rounded-full px-2.5 py-0.5 font-medium transition-colors",
              active
                ? "bg-background text-foreground shadow-xs"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {it.label}
          </button>
        );
      })}
    </div>
  );
}

// ─── Where it went — Map (treemap) and List variants ──────────────────────

interface CategoryRow {
  id: string;
  name: string;
  color: string | null;
  icon: string | null;
  amount: number;
}

function WhereItWentEmptyState({ hasNoIncludedAccounts }: { hasNoIncludedAccounts: boolean }) {
  const { t } = useTranslation();
  return (
    <div className="py-6 text-center">
      {hasNoIncludedAccounts ? (
        <div className="space-y-2">
          <p className="text-muted-foreground text-sm">
            {t("spending:tabContent.noAccountsSelected")}
          </p>
          <Link
            to="/settings/spending"
            className="text-foreground inline-flex text-xs underline-offset-4 hover:underline"
          >
            {t("spending:tabContent.openSpendingSettings")}
          </Link>
        </div>
      ) : (
        <p className="text-muted-foreground text-sm">
          {t("spending:hierarchy.noCategorizedSpending")}
        </p>
      )}
    </div>
  );
}

interface CategoryTreemapNodeProps {
  depth?: number;
  x?: number;
  y?: number;
  width?: number;
  height?: number;
  name?: string;
  amount?: number;
  pct?: number;
  fill?: string;
  currency?: string;
  id?: string;
}

interface CategoryTreemapNodeMonoProps extends CategoryTreemapNodeProps {
  accent?: string | null;
  onActivate?: (id: string) => void;
}

function CategoryTreemapMono({
  rows,
  total,
  currency,
  themeColor,
  hasNoIncludedAccounts,
  activityHrefFor,
}: {
  rows: CategoryRow[];
  total: number;
  currency: string;
  themeColor: string;
  hasNoIncludedAccounts: boolean;
  activityHrefFor: (id: string) => string;
}) {
  const { t } = useTranslation();
  const numberFormatting = useNumberFormatting();
  const navigate = useNavigate();

  if (rows.length === 0 || total <= 0) {
    return <WhereItWentEmptyState hasNoIncludedAccounts={hasNoIncludedAccounts} />;
  }

  const top = rows.slice(0, 8);
  const restAmount = rows.slice(8).reduce((s, r) => s + r.amount, 0);
  const data: {
    name: string;
    amount: number;
    fill: string;
    accent: string | null;
    id: string;
    pct: number;
  }[] = top.map((r) => ({
    name: r.name,
    amount: r.amount,
    fill: themeColor,
    accent: r.color,
    id: r.id,
    pct: total > 0 ? (r.amount / total) * 100 : 0,
  }));
  if (restAmount > 0) {
    data.push({
      name: t("spending:hero.other"),
      amount: restAmount,
      fill: themeColor,
      accent: null,
      id: "__other__",
      pct: total > 0 ? (restAmount / total) * 100 : 0,
    });
  }

  return (
    <div className="border-border/60 bg-card/40 overflow-hidden rounded-xl border p-4 backdrop-blur-xl md:p-5">
      <div className="h-55 w-full">
        <ResponsiveContainer width="100%" height="100%">
          <Treemap
            data={data}
            dataKey="amount"
            aspectRatio={4 / 3}
            stroke="transparent"
            content={
              (
                <CategoryTreemapNodeMono
                  currency={currency}
                  onActivate={(id) => {
                    if (id && id !== "__other__") {
                      navigate(activityHrefFor(id));
                    }
                  }}
                />
              ) as unknown as React.ReactElement
            }
            isAnimationActive={false}
            onClick={(node: unknown) => {
              const id = (node as { id?: string } | null)?.id;
              if (id && id !== "__other__") {
                navigate(activityHrefFor(id));
              }
            }}
          >
            <Tooltip
              cursor={{ fill: "var(--muted)", opacity: 0.3 }}
              content={({ active, payload }) => {
                if (!active || !payload?.length) return null;
                const p = payload[0].payload as { name: string; amount: number; pct: number };
                return (
                  <div className="bg-background rounded-md border px-3 py-2 text-xs shadow-sm">
                    <div className="text-foreground font-semibold">{p.name}</div>
                    <div className="text-muted-foreground tabular-nums">
                      <PrivacyAmount value={p.amount} currency={currency} /> ·{" "}
                      {numberFormatting.formatPercent(p.pct / 100, { digits: 1 })}
                    </div>
                  </div>
                );
              }}
            />
          </Treemap>
        </ResponsiveContainer>
      </div>
    </div>
  );
}

const CategoryTreemapNodeMono: FC<CategoryTreemapNodeMonoProps> = ({
  depth = 0,
  x = 0,
  y = 0,
  width = 0,
  height = 0,
  name,
  amount = 0,
  pct = 0,
  fill = "#7DB3D9",
  currency = "USD",
  accent,
  id,
  onActivate,
}) => {
  const formatting = useAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  if (depth === 0) return null;

  const showName = width > 56 && height > 32;
  const labelFontSize = Math.max(9.5, Math.min(11.5, Math.min(width, height) * 0.11));
  const amountFontSize = Math.max(11, Math.min(15, Math.min(width, height) * 0.15));
  const pctFontSize = 10;
  const padX = Math.max(10, width * 0.05);
  const padY = Math.max(10, height * 0.07);

  const fillOpacity = 0.12 + Math.min(0.55, (pct / 30) * 0.55);
  const dotR = Math.max(2.5, Math.min(4, Math.min(width, height) * 0.04));
  const showDot = accent && width > 40 && height > 28;

  const amountText = isBalanceHidden ? "••••" : formatting.formatAmount(amount, currency);
  const pctText = numberFormatting.formatPercent(pct / 100, { digits: 1 });
  // Estimate from the visible characters; right-to-left pages add bidi marks.
  const amountTextW = stripBidiControls(amountText).length * amountFontSize * 0.58;
  const pctTextW = stripBidiControls(pctText).length * pctFontSize * 0.6;
  const innerW = Math.max(0, width - padX * 2);
  const showAmount = width > 60 && height > 48;
  const showPct = showAmount && height > 70 && amountTextW + pctTextW + 8 <= innerW;

  const isOther = id === "__other__";
  const isClickable = !!id && !isOther;
  const a11yProps = isClickable
    ? {
        role: "button" as const,
        tabIndex: 0,
        "aria-label": `${name ?? t("spending:filters.category")}: ${amountText}, ${pctText}`,
        onKeyDown: (e: React.KeyboardEvent<SVGGElement>) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onActivate?.(id);
          }
        },
      }
    : {};

  return (
    <g style={{ cursor: isClickable ? "pointer" : "default" }} {...a11yProps}>
      <rect
        x={x + 1}
        y={y + 1}
        width={Math.max(0, width - 2)}
        height={Math.max(0, height - 2)}
        rx={5}
        ry={5}
        fill={fill}
        fillOpacity={fillOpacity}
        stroke={fill}
        strokeOpacity={0.4}
        strokeWidth={0.75}
      />
      {showDot && (
        <circle cx={x + padX + dotR} cy={y + padY + dotR} r={dotR} fill={accent ?? "transparent"} />
      )}
      {/* Visual labels — the parent <g> already carries an aria-label with
          the full "<name>: <amount>, <pct>" string, so the SVG <text> nodes
          are decorative and would otherwise double-announce on screen
          readers. */}
      {showName && (
        <text
          x={x + padX + (showDot ? dotR * 2 + 6 : 0)}
          y={y + padY + labelFontSize - 2}
          fill="var(--foreground)"
          className="font-semibold uppercase"
          style={{ fontSize: labelFontSize, letterSpacing: "0.06em", opacity: 0.7 }}
          aria-hidden
        >
          {truncateForBox(
            name ?? "",
            width - padX * 2 - (showDot ? dotR * 2 + 6 : 0),
            labelFontSize,
          )}
        </text>
      )}
      {showAmount && (
        <text
          x={x + padX}
          y={y + height - padY}
          fill="var(--foreground)"
          className="font-semibold tabular-nums"
          style={{ fontSize: amountFontSize, opacity: 0.92 }}
          aria-hidden
        >
          {truncateForBox(amountText, innerW - (showPct ? pctTextW + 8 : 0), amountFontSize)}
        </text>
      )}
      {showPct && (
        <text
          x={x + width - padX}
          y={y + height - padY}
          textAnchor="end"
          fill="var(--foreground)"
          className="tabular-nums"
          style={{ fontSize: pctFontSize, opacity: 0.5 }}
          aria-hidden
        >
          {pctText}
        </text>
      )}
    </g>
  );
};

export function CategoryRankedBar({
  rows,
  total,
  currency,
  themeColor,
  groupRows = [],
  hasNoIncludedAccounts,
  activityHrefFor,
}: {
  rows: CategoryRow[];
  total: number;
  currency: string;
  themeColor: string;
  hasNoIncludedAccounts: boolean;
  /**
   * Budget groups (Needs / Wants / …). When any category here is assigned to a
   * group, the list switches to a grouped layout with collapsible group rows.
   */
  groupRows?: import("../types/budget").BudgetGroupRow[];
  activityHrefFor: (id: string) => string;
}) {
  const formatting = useAmountFormatting();
  const numberFormatting = useNumberFormatting();
  const { t } = useTranslation();
  const { isBalanceHidden } = useBalancePrivacy();
  // Memoize derivations so we don't rebuild the Map + reduce + slices on every
  // parent re-render — this card lives inside a chart-heavy page.
  const derived = useMemo(() => {
    const categoryGroup = new Map<string, { id: string; name: string; color: string | null }>();
    for (const g of groupRows) {
      // Rows here are spending categories; a savings one may share an id.
      for (const cat of g.categories.filter((c) => c.taxonomyId === SPENDING_TAXONOMY)) {
        categoryGroup.set(cat.categoryId, {
          id: g.group.id,
          name: g.group.name,
          color: g.group.color,
        });
      }
    }
    const hasAnyGroup = rows.some((r) => categoryGroup.has(r.id));
    const categorizedSum = rows.reduce((s, r) => s + r.amount, 0);
    const uncategorizedAmount = Math.max(0, total - categorizedSum);

    const top = rows.slice(0, 7);
    const restAmount = rows.slice(7).reduce((s, r) => s + r.amount, 0);
    const barSegments: CategoryRow[] = [...top];
    if (restAmount > 0) {
      barSegments.push({
        id: "__other__",
        name: t("spending:hero.other"),
        amount: restAmount,
        color: null,
        icon: null,
      });
    }
    return { categoryGroup, hasAnyGroup, uncategorizedAmount, top, restAmount, barSegments };
  }, [rows, total, groupRows, t]);

  if (rows.length === 0 || total <= 0) {
    return <WhereItWentEmptyState hasNoIncludedAccounts={hasNoIncludedAccounts} />;
  }

  const { categoryGroup, hasAnyGroup, uncategorizedAmount, top, restAmount, barSegments } = derived;

  const StackedBar = (
    <div className="bg-foreground/10 relative flex h-3 w-full overflow-hidden rounded-full">
      {barSegments.map((s, i) => {
        const share = (s.amount / total) * 100;
        const color = s.color ?? themeColor;
        return (
          <div
            key={s.id}
            className="h-full transition-opacity hover:opacity-80"
            style={{
              width: `${share}%`,
              backgroundColor: color,
              opacity: 0.85 - i * 0.05,
              borderRight: "1px solid var(--card)",
            }}
            title={`${s.name} — ${
              isBalanceHidden ? "••••" : formatting.formatAmount(s.amount, currency)
            } (${numberFormatting.formatPercent(share / 100, { digits: 1 })})`}
          />
        );
      })}
    </div>
  );

  if (hasAnyGroup) {
    // Group rows by their group assignment; unassigned categories + the
    // uncategorized bucket fall into a synthetic "Other" group.
    interface Bucket {
      id: string;
      name: string;
      color: string | null;
      categories: CategoryRow[];
      total: number;
    }
    const buckets = new Map<string, Bucket>();
    const ensureBucket = (id: string, name: string, color: string | null) => {
      let b = buckets.get(id);
      if (!b) {
        b = { id, name, color, categories: [], total: 0 };
        buckets.set(id, b);
      }
      return b;
    };
    // Seed declared groups first so they keep the user's sortOrder when totals tie.
    for (const g of groupRows) ensureBucket(g.group.id, g.group.name, g.group.color);

    // The backend ships an "Other" system group (key="other"). Reuse it for
    // unassigned categories so we don't render two "Other" rows side by side.
    const fallbackGroup =
      groupRows.find((g) => g.group.key === "other") ??
      groupRows.find((g) => g.group.name.toLowerCase() === "other");
    const ensureOther = () =>
      fallbackGroup
        ? ensureBucket(fallbackGroup.group.id, fallbackGroup.group.name, fallbackGroup.group.color)
        : ensureBucket("__other__", t("spending:hero.other"), null);

    for (const row of rows) {
      let b: Bucket;
      if (row.id === SAVINGS_ROW_ID) {
        b = ensureBucket(SAVINGS_ROW_ID, t("spending:cashFlow.saving"), SAVINGS_ROW_COLOR);
      } else {
        const g = categoryGroup.get(row.id);
        b = g ? ensureBucket(g.id, g.name, g.color) : ensureOther();
      }
      b.categories.push(row);
      b.total += row.amount;
    }
    if (uncategorizedAmount > 0.01) {
      const b = ensureOther();
      b.categories.push({
        id: "__uncategorized__",
        name: t("spending:tabContent.uncategorizedReview"),
        color: null,
        icon: null,
        amount: uncategorizedAmount,
      });
      b.total += uncategorizedAmount;
    }

    // Preserve insertion order: declared groups follow the user's `sortOrder`
    // from the backend (mockup convention), and the synthetic "Other" bucket
    // naturally lands last because it's only created on demand.
    const orderedBuckets = Array.from(buckets.values()).filter((b) => b.total > 0);

    return (
      <div className="spending-category-list">
        {StackedBar}
        <div className="spending-category-grid mt-3 gap-y-2">
          {orderedBuckets.map((bucket) => (
            <GroupedCategoryBlock
              key={bucket.id}
              bucket={bucket}
              total={total}
              currency={currency}
              themeColor={themeColor}
              activityHrefFor={activityHrefFor}
            />
          ))}
        </div>
      </div>
    );
  }

  const uncategorizedShare = total > 0 ? (uncategorizedAmount / total) * 100 : 0;
  return (
    <div className="spending-category-list border-border/60 bg-card/40 overflow-hidden rounded-xl border p-4 backdrop-blur-xl md:p-5">
      {StackedBar}

      <div className="spending-category-grid mt-3 gap-y-1.5">
        {top.map((r, i) => (
          <SpendingCategoryRow
            key={r.id}
            name={r.name}
            amount={r.amount}
            currency={currency}
            share={(r.amount / total) * 100}
            action={{ to: activityHrefFor(r.id) }}
            marker={
              <span
                className="block size-2.5 rounded-sm"
                style={{ backgroundColor: r.color ?? themeColor, opacity: 0.85 - i * 0.05 }}
              />
            }
          />
        ))}
        {uncategorizedAmount > 0.01 && (
          <SpendingCategoryRow
            name={t("spending:tabContent.uncategorizedImprove")}
            amount={uncategorizedAmount}
            currency={currency}
            share={uncategorizedShare}
            action={{ to: activityHrefFor("__uncategorized__") }}
            marker={<Icons.AlertCircle className="text-muted-foreground size-3" />}
            className="border-border/60 mt-1 border-dashed"
            nameClassName="text-foreground/80"
          />
        )}
        {restAmount > 0 && (
          <div className="text-muted-foreground/60 text-2xs col-span-full px-1 pt-1">
            {t("spending:tabContent.plusMore", { count: rows.length - 7 })} ·{" "}
            <PrivacyAmount value={restAmount} currency={currency} />
          </div>
        )}
      </div>
    </div>
  );
}

export function GroupedCategoryBlock({
  bucket,
  total,
  currency,
  themeColor,
  activityHrefFor,
}: {
  bucket: {
    id: string;
    name: string;
    color: string | null;
    categories: CategoryRow[];
    total: number;
  };
  total: number;
  currency: string;
  themeColor: string;
  activityHrefFor: (id: string) => string;
}) {
  const { t } = useTranslation();
  const [expanded, setExpanded] = useState(false);
  const share = total > 0 ? (bucket.total / total) * 100 : 0;
  const accent = bucket.color ?? themeColor;
  // Sort categories by spend descending, but always pin the uncategorized
  // bucket to the end — it's a "to-do" row, not a normal category.
  const sortedCats = useMemo(
    () =>
      bucket.categories.slice().sort((a, b) => {
        if (a.id === "__uncategorized__") return 1;
        if (b.id === "__uncategorized__") return -1;
        return b.amount - a.amount;
      }),
    [bucket.categories],
  );

  return (
    <div className="spending-category-group gap-y-0.5">
      <SpendingCategoryRow
        name={getBudgetGroupLabel(t, bucket.id, bucket.name)}
        amount={bucket.total}
        currency={currency}
        share={share}
        action={{ expanded, toggle: () => setExpanded((v) => !v) }}
        nameClassName="text-foreground font-semibold tracking-wide uppercase"
        marker={
          <span className="flex items-center gap-2.5">
            <Icons.ChevronRight
              className={cn(
                "text-muted-foreground/70 size-3 shrink-0 transition-transform",
                expanded ? "rotate-90" : "rtl:rotate-180",
              )}
            />
            <span className="size-2.5 shrink-0 rounded-sm" style={{ backgroundColor: accent }} />
          </span>
        }
      />
      {expanded &&
        sortedCats.map((cat) => (
          <SpendingCategoryRow
            key={cat.id}
            name={cat.name}
            amount={cat.amount}
            currency={currency}
            share={total > 0 ? (cat.amount / total) * 100 : 0}
            action={{ to: activityHrefFor(cat.id) }}
            amountClassName="font-medium"
            nameClassName={
              cat.id === "__uncategorized__" ? "text-muted-foreground/90 italic" : undefined
            }
            marker={
              <span
                className="me-px block size-2 justify-self-end rounded-sm"
                style={{ backgroundColor: cat.color ?? accent }}
              />
            }
          />
        ))}
    </div>
  );
}

function truncateForBox(text: string, boxWidth: number, fontSize: number): string {
  if (!text) return "";
  const charW = fontSize * 0.62;
  const max = Math.max(2, Math.floor(boxWidth / charW));
  return text.length > max ? text.slice(0, Math.max(1, max - 1)) + "…" : text;
}
