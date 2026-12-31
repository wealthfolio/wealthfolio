import { isValuationComplete } from "@/lib/valuation";
import { useAccounts } from "@/hooks/use-accounts";
import { useNetWorth, useNetWorthHistory } from "@/hooks/use-alternative-assets";
import { usePortfolioAllocations } from "@/hooks/use-portfolio-allocations";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { isIncludedIn } from "@/lib/account-meta";
import { getNetWorthCategoryLabel } from "@/lib/net-worth-category-label";
import { useSettingsContext } from "@/lib/settings-provider";
import { localizeAllocation } from "@/lib/taxonomy-labels";
import type { AccountScope } from "@/lib/types";
import { formatDateISO, parseLocalDate } from "@/lib/utils";
import Balance from "@/pages/dashboard/balance";
import { AllocationDetailSheet } from "@/pages/holdings/components/allocation-detail-sheet";
import { DashboardCard } from "@/components/dashboard-card";
import { HealthStatusIndicator } from "@/components/health-status-icon";
import { PrivacyToggle } from "@/components/privacy-toggle";
import {
  GainAmount,
  GainPercent,
  IntervalSelector,
  useDateFormatting,
  useNumberFormatting,
  type TimePeriod,
} from "@wealthfolio/ui";
import { DatePeriodPicker } from "@/features/spending/components/date-period-picker";
import { PeriodNavigation } from "@/features/spending/components/period-navigation";
import { useDashboardPeriod } from "@/pages/dashboard/use-dashboard-period";
import { yearRange } from "@/features/spending/lib/year-period";
import { Icons } from "@wealthfolio/ui/components/ui/icons";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router-dom";
import { BreakdownTable } from "./components/breakdown-table";
import { CategoryDetailSheet } from "./components/category-detail-sheet";
import { NetWorthAttention } from "./components/net-worth-attention";
import { MomentumCard } from "./components/momentum-card";
import {
  THEME_COLOR_LIGHT,
  computeMomentum,
  computeVelocity,
  deriveChange,
  formatChangePercent,
  investmentAllocation,
  isPlainPercent,
  parseHistory,
  themeColorTint,
  toneClass,
  type ParsedNetWorth,
  type SelectedCategory,
} from "./components/utils";
import { VelocityCard } from "./components/velocity-card";
import { NetWorthChart } from "./net-worth-chart";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";

const DEFAULT_INTERVAL: TimePeriod = "ALL";
// Read only until any dashboard tab picks a shared period.
const INTERVAL_STORAGE_KEY = "networth-interval";
const MS_PER_DAY = 86_400_000;

export function NetWorthContent() {
  const { t } = useTranslation();
  const formatting = useNumberFormatting();
  const dateFormatting = useDateFormatting();
  const { settings } = useSettingsContext();
  const currentDateISO = formatZonedDateKey(new Date(), settings?.timezone);
  const isMobile = useIsMobileViewport();

  const period = useDashboardPeriod(currentDateISO, {
    key: INTERVAL_STORAGE_KEY,
    initial: DEFAULT_INTERVAL,
  });
  const { code: periodCode, range: dateRange } = period;
  // A local Date carries the configured calendar day for the date-only interval helper.
  const currentDate = useMemo(() => parseLocalDate(currentDateISO), [currentDateISO]);

  // ISO date strings for the selected-range history query.
  const historyDates = useMemo(() => {
    if (!dateRange?.from) return null;
    const endDate = dateRange.to ?? currentDate;
    return { startDate: formatDateISO(dateRange.from), endDate: formatDateISO(endDate) };
  }, [currentDate, dateRange]);

  // Extended range covering an equal prior window (for Momentum) and the trailing
  // year (for the Velocity multiple), so both come from one extra query. ALL has
  // no meaningful equal prior window, so avoid asking the backend for decades of
  // extra daily history.
  const longHistoryDates = useMemo(() => {
    if (!dateRange?.from || periodCode === "ALL") return null;
    const end = dateRange.to ?? currentDate;
    const rangeMs = end.getTime() - dateRange.from.getTime();
    const priorStart =
      period.customYear !== null
        ? yearRange(period.customYear - 1).from
        : new Date(dateRange.from.getTime() - rangeMs);
    const yearStart = new Date(end.getTime() - 366 * MS_PER_DAY);
    const start = priorStart < yearStart ? priorStart : yearStart;
    return { startDate: formatDateISO(start), endDate: formatDateISO(end) };
  }, [currentDate, dateRange, periodCode, period.customYear]);

  // A day clicked on the chart pins the balance sheet to that day. The pin belongs to the
  // range it was made in, so changing the period drops it.
  const rangeKey = historyDates ? `${historyDates.startDate}:${historyDates.endDate}` : "";
  const [pin, setPin] = useState<{ date: string; rangeKey: string } | null>(null);
  const pinnedDate = pin && pin.rangeKey === rangeKey ? pin.date : null;
  // Drop a pin from another range, so returning to that range does not bring it back.
  if (pin && pin.rangeKey !== rangeKey) setPin(null);

  // Otherwise a past period shows the balance sheet on its last day, so values, breakdown
  // and change all describe the same period; the current period shows today's.
  // A period that ends before today (a past month or year, or a range dragged out on the
  // chart) is valued on its last day.
  const periodEndISO =
    historyDates && historyDates.endDate < currentDateISO ? historyDates.endDate : currentDateISO;
  const endsBeforeToday = periodEndISO !== currentDateISO;
  const valuationDateISO = pinnedDate ?? periodEndISO;
  const {
    data: netWorthData,
    isLoading,
    isError,
    error,
  } = useNetWorth({
    date: valuationDateISO,
  });

  const { data: historyData, isLoading: isHistoryLoading } = useNetWorthHistory({
    startDate: historyDates?.startDate ?? "",
    endDate: historyDates?.endDate ?? "",
    enabled: !!historyDates,
  });

  const { data: longHistoryData } = useNetWorthHistory({
    startDate: longHistoryDates?.startDate ?? "",
    endDate: longHistoryDates?.endDate ?? "",
    enabled: !!longHistoryDates,
  });

  const parsedData = useMemo((): ParsedNetWorth | null => {
    if (!netWorthData) return null;
    return {
      netWorth: netWorthData.netWorth,
      assets: {
        total: netWorthData.assets.total,
        breakdown: (netWorthData.assets.breakdown || []).map((item) => ({
          category: item.category,
          name: getNetWorthCategoryLabel(t, item.category, item.name),
          value: item.value,
          assetId: item.assetId,
          children: (item.children ?? []).map((child) => ({
            category: child.category,
            name: child.name,
            value: child.value,
            assetId: child.assetId,
          })),
        })),
      },
      liabilities: {
        total: netWorthData.liabilities.total,
        breakdown: (netWorthData.liabilities.breakdown || []).map((item) => ({
          category: item.category,
          name: item.name,
          value: item.value,
          assetId: item.assetId,
          firstValueDate: item.firstValueDate,
        })),
      },
    };
  }, [netWorthData, t]);

  const parsedHistory = useMemo(() => parseHistory(historyData), [historyData]);
  // The breakdown's change column runs from the period start to the pinned day.
  const breakdownHistory = useMemo(
    () => (pinnedDate ? parsedHistory.filter((point) => point.date <= pinnedDate) : parsedHistory),
    [parsedHistory, pinnedDate],
  );
  const longHistory = useMemo(() => parseHistory(longHistoryData), [longHistoryData]);
  const hasIncompleteValuation =
    !isValuationComplete(netWorthData?.valueStatus) ||
    (historyData?.some((point) => !isValuationComplete(point.valueStatus)) ?? false);
  const missingFx = useMemo(
    () => [
      ...(netWorthData?.missingFx ?? []),
      ...(historyData?.flatMap((point) => point.missingFx ?? []) ?? []),
    ],
    [netWorthData?.missingFx, historyData],
  );

  const velocity = useMemo(() => computeVelocity(parsedHistory), [parsedHistory]);
  const trailingYearMonthly = useMemo(() => {
    if (periodCode === "ALL" || !velocity) return undefined;
    const cutoff = formatDateISO(new Date(currentDate.getTime() - 366 * MS_PER_DAY));
    const trailing = computeVelocity(longHistory.filter((point) => point.date >= cutoff));
    const yearAgo = formatDateISO(new Date(currentDate.getTime() - 365 * MS_PER_DAY));
    // Do not label a partial history as a 12-month average.
    if (!trailing || trailing.startDate > yearAgo) return undefined;
    // A range spanning (nearly) the whole trailing year always compares at ~1×.
    if (trailing.months - velocity.months < 1) return undefined;
    return trailing.perMonth;
  }, [longHistory, periodCode, currentDate, velocity]);
  const momentum = useMemo(() => {
    if (!historyDates || periodCode === "ALL") return null;
    return computeMomentum(
      longHistory,
      historyDates.startDate,
      historyDates.endDate,
      period.customYear,
    );
  }, [longHistory, historyDates, periodCode, period.customYear]);

  // Net worth change over the selected range (to the pinned day, when one is pinned), on the
  // same history and baseline rules as the breakdown rows so the header and the table agree.
  const netWorthChange = useMemo(
    () =>
      deriveChange(
        breakdownHistory.map((point) => point.netWorth),
        false,
      ),
    [breakdownHistory],
  );

  // Show percentages and multiples for positive starts and nonnegative ends.
  // Keep the shared change calculation unchanged for the breakdown rows.
  const showChangeRatio =
    breakdownHistory.length >= 2 &&
    breakdownHistory[0].netWorth > 0 &&
    breakdownHistory[breakdownHistory.length - 1].netWorth >= 0;

  const currency = netWorthData?.currency || settings?.baseCurrency || "USD";
  const periodLabel = periodCode ?? period.label;
  // All Time starts at the epoch; the first day with history is the meaningful start.
  const breakdownStartISO =
    historyDates && parsedHistory[0] && parsedHistory[0].date > historyDates.startDate
      ? parsedHistory[0].date
      : historyDates?.startDate;
  const breakdownPeriodLabel =
    pinnedDate && breakdownStartISO
      ? `${dateFormatting.formatCalendarDate(breakdownStartISO)} – ${dateFormatting.formatCalendarDate(pinnedDate)}`
      : periodLabel;
  const localizedPeriodLabel = period.label;

  // Breakdown row → detail drawer. Investments open the existing asset-class
  // allocation sheet; every other row opens the category detail sheet.
  const [selected, setSelected] = useState<SelectedCategory | null>(null);
  // The account the investments drawer is for, kept while the drawer closes.
  const [investmentAccount, setInvestmentAccount] = useState<{ id: string; name: string }>();
  const investmentAccountId = investmentAccount?.id;
  // Net Worth's accounts, not those of the Investments tab.
  const { accounts } = useAccounts({ filterActive: false });
  const investmentScope = useMemo<AccountScope>(
    () =>
      investmentAccountId
        ? { type: "account", accountId: investmentAccountId }
        : {
            type: "accounts",
            accountIds: accounts.filter((a) => isIncludedIn(a.meta, "netWorth")).map((a) => a.id),
          },
    [accounts, investmentAccountId],
  );
  const {
    allocations,
    isLoading: allocationsLoading,
    isError: allocationsFailed,
    refetch: refetchAllocations,
  } = usePortfolioAllocations(investmentScope);
  const handleSelect = (next: SelectedCategory) => {
    if (next.isInvestment) {
      setInvestmentAccount(next.accountId ? { id: next.accountId, name: next.name } : undefined);
    }
    setSelected(next);
  };
  const investmentsAlloc = useMemo(
    () =>
      investmentAllocation(
        allocations?.assetClasses && localizeAllocation(t, allocations.assetClasses),
      ),
    [allocations, t],
  );
  const investmentSheetOpen = !!selected && selected.isInvestment;
  const categorySheetOpen = !!selected && !selected.isInvestment;

  if (isError && error) {
    return (
      <div className="flex min-h-[50vh] items-center justify-center p-8">
        <div className="text-center">
          <div className="text-destructive-subtle-foreground mx-auto mb-4 flex h-12 w-12 items-center justify-center rounded-full bg-current/15">
            <Icons.AlertTriangle className="h-6 w-6" />
          </div>
          <p className="text-destructive text-lg font-medium">
            {t("insights:networth.failed_to_load")}
          </p>
          <p className="text-muted-foreground mt-2 text-sm">{error?.message}</p>
          {/* Health Center usually explains why the figure failed to load. */}
          <div className="mt-4 flex justify-center">
            <HealthStatusIndicator />
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="flex min-h-full flex-col">
      {/* Top section: Net Worth value */}
      <div className="px-4 pt-2 pb-6 md:px-6 md:pb-2 lg:px-8">
        <div className="flex items-start gap-2">
          <div className="min-w-0">
            <div
              className="flex max-w-full flex-wrap items-center gap-x-1"
              data-testid="dashboard-period-header"
            >
              <div
                className="text-muted-foreground/80 text-2xs font-semibold tracking-[0.12em] uppercase"
                data-testid="dashboard-period-caption"
              >
                {t("dashboard:tabs.net_worth")} · {localizedPeriodLabel}
              </div>
              <PeriodNavigation navigation={period.navigation} />
            </div>
            <div className="flex flex-wrap items-center gap-2">
              {(endsBeforeToday || pinnedDate) && (
                <span className="text-muted-foreground w-full text-xs">
                  {valuationDateISO === currentDateISO
                    ? t("common:currentValue")
                    : t("common:valueOnDate", {
                        date: dateFormatting.formatCalendarDate(valuationDateISO),
                      })}
                  {pinnedDate && (
                    <button
                      type="button"
                      className="hover:text-foreground ms-2 underline underline-offset-4"
                      onClick={() => setPin(null)}
                    >
                      {t("insights:networth.back_to_period_end")}
                    </button>
                  )}
                </span>
              )}
              <Balance
                isLoading={isLoading}
                isUnavailable={
                  !!netWorthData?.valueStatus && netWorthData.valueStatus !== "complete"
                }
                targetValue={parsedData?.netWorth ?? 0}
                currency={currency}
                displayCurrency={true}
                displayDecimal={false}
                compact={isMobile}
              />
              <PrivacyToggle variant="ghost" />
              <HealthStatusIndicator />
            </div>
            <div className="text-md flex min-h-5 flex-wrap items-center gap-x-3">
              {isHistoryLoading ? (
                <div className="flex items-center gap-3 pt-1">
                  <Skeleton className="h-4 w-24" />
                  <div className="border-secondary my-1 border-e pe-2" />
                  <Skeleton className="h-4 w-16" />
                </div>
              ) : parsedHistory.length < 2 ? (
                <span className="text-muted-foreground text-sm">
                  {t("performance:not_available")}
                </span>
              ) : (
                <>
                  <GainAmount
                    className="lg:text-md text-sm font-light"
                    value={netWorthChange.amount}
                    currency={currency}
                    displayCurrency={false}
                  />
                  {showChangeRatio && (
                    <>
                      <div className="border-secondary my-1 border-e pe-2" />
                      {isPlainPercent(netWorthChange.percent) ? (
                        <GainPercent
                          className="lg:text-md text-sm font-light"
                          value={netWorthChange.percent}
                          animated={true}
                        />
                      ) : (
                        <span
                          className={`lg:text-md text-sm font-light ${toneClass(netWorthChange.amount)}`}
                        >
                          {formatChangePercent(
                            netWorthChange,
                            t("insights:networth.breakdown_table.new"),
                            formatting,
                          )}
                        </span>
                      )}
                    </>
                  )}
                </>
              )}
              {(period.isHistorical || !!period.customRange || !!pinnedDate) && (
                <span className="text-muted-foreground text-sm font-light">
                  {t("insights:networth.breakdown_table.change_over", {
                    period: pinnedDate ? breakdownPeriodLabel : localizedPeriodLabel,
                  })}
                </span>
              )}
            </div>
          </div>
        </div>
      </div>

      {/* Wrapper: chart + content with continuous gradient */}
      <div
        className="flex grow flex-col"
        style={{
          backgroundImage: `linear-gradient(to top, ${themeColorTint(30)}, ${themeColorTint(15)} 50%, transparent 100%)`,
        }}
      >
        {/* Chart section */}
        <div className="h-70">
          {isHistoryLoading ? (
            <div className="flex h-full items-center justify-center">
              <Skeleton className="h-full w-full" />
            </div>
          ) : historyData && historyData.length > 0 ? (
            <NetWorthChart
              data={historyData}
              isLoading={isHistoryLoading}
              selectedDate={pinnedDate}
              onSelectDate={(date) => setPin(date === periodEndISO ? null : { date, rangeKey })}
            />
          ) : (
            <div className="flex h-full flex-col items-center justify-center">
              <Icons.TrendingUp className="text-muted-foreground/30 mb-3 h-12 w-12" />
              <p className="text-muted-foreground text-sm">
                {t("insights:networth.no_history_data")}
              </p>
            </div>
          )}
          {/* A custom period without data still needs the way back to a preset. */}
          {(!!historyData?.length || periodCode === null) && (
            <div className="flex w-full justify-center">
              <div className="pointer-events-auto relative z-20 flex w-full max-w-screen-sm min-w-0 items-center justify-center gap-1.5 pe-4 sm:max-w-screen-md md:max-w-2xl md:pe-0 lg:max-w-3xl">
                <IntervalSelector
                  className="w-auto"
                  onIntervalSelect={period.selectPreset}
                  isLoading={isHistoryLoading}
                  value={period.selectedPreset}
                />
                <DatePeriodPicker
                  customMonth={period.customMonth}
                  customRange={period.customRange}
                  customYear={period.customYear}
                  maxYear={period.maxYear}
                  onCustomYearChange={period.selectYear}
                  selectionLabel={
                    period.customMonth || period.customYear !== null ? period.label : undefined
                  }
                  maxMonth={period.maxMonth}
                  onCustomMonthChange={period.selectMonth}
                  onCustomRangeChange={period.selectRange}
                />
              </div>
            </div>
          )}
        </div>

        {/* Content section */}
        <div className="grow px-4 pt-14 pb-[calc(var(--bottom-nav-clearance)+1rem)] md:px-6 md:pt-12 md:pb-[calc(var(--bottom-nav-clearance)+1.5rem)] lg:px-10 lg:pt-14 lg:pb-[calc(var(--bottom-nav-clearance)+2rem)]">
          {/* Phones clip every grid sideways (globals.css), which cuts the cards' shadow. */}
          <div className="grid grid-cols-1 gap-8 overflow-visible! lg:grid-cols-3 lg:gap-12">
            {/* Left column: Breakdown */}
            <div className="lg:col-span-2">
              {isLoading || isHistoryLoading ? (
                <DashboardCard title={t("insights:networth.breakdown")}>
                  <div className="space-y-4">
                    {Array.from({ length: 5 }).map((_, i) => (
                      <div key={i} className="flex items-center justify-between">
                        <Skeleton className="h-4 w-32" />
                        <Skeleton className="h-4 w-24" />
                      </div>
                    ))}
                  </div>
                </DashboardCard>
              ) : parsedData ? (
                <BreakdownTable
                  data={parsedData}
                  history={breakdownHistory}
                  currency={currency}
                  periodLabel={breakdownPeriodLabel}
                  dateFrom={historyDates?.startDate}
                  dateTo={valuationDateISO}
                  isIncomplete={!isValuationComplete(netWorthData?.valueStatus)}
                  onSelect={handleSelect}
                />
              ) : (
                <div
                  className="border-warning-subtle-border rounded-xl border p-6 text-center md:p-8"
                  style={{ backgroundColor: THEME_COLOR_LIGHT }}
                >
                  <p className="text-sm">{t("insights:networth.no_assets_found")}</p>
                  <Link
                    to="/holdings"
                    className="text-muted-foreground hover:text-foreground mt-2 inline-flex items-center gap-1 text-xs underline-offset-4 hover:underline"
                  >
                    {t("insights:networth.add_first_asset")}
                    <Icons.ChevronRight className="h-3 w-3 rtl:rotate-180" />
                  </Link>
                </div>
              )}
            </div>

            {/* Right column: insight cards */}
            <div className="space-y-6 lg:col-span-1">
              {velocity && (
                <VelocityCard
                  velocity={velocity}
                  trailingYearMonthly={trailingYearMonthly}
                  currency={currency}
                  periodLabel={localizedPeriodLabel}
                />
              )}

              {momentum && (
                <MomentumCard momentum={momentum} currency={currency} periodLabel={periodLabel} />
              )}

              <NetWorthAttention
                staleAssets={netWorthData?.staleAssets ?? []}
                hasIncompleteValuation={hasIncompleteValuation}
                missingFx={missingFx}
              />
            </div>
          </div>
        </div>
      </div>

      {/* Detail drawers — Investments reuses the asset-class allocation sheet;
          all other rows open the category detail sheet. */}
      <AllocationDetailSheet
        isOpen={investmentSheetOpen}
        onOpenChange={(open) => {
          if (!open) setSelected(null);
        }}
        allocation={investmentsAlloc}
        accountFilter={investmentScope}
        title={investmentAccount?.name}
        isLoading={allocationsLoading}
        isError={allocationsFailed}
        onRetry={() => void refetchAllocations()}
        baseCurrency={currency}
        note={
          valuationDateISO === currentDateISO
            ? undefined
            : t("insights:networth.investments_as_of_today", {
                date: dateFormatting.formatCalendarDate(valuationDateISO),
              })
        }
      />
      <CategoryDetailSheet
        open={categorySheetOpen}
        onOpenChange={(open) => {
          if (!open) setSelected(null);
        }}
        selected={selected}
        history={breakdownHistory}
        currency={currency}
        periodLabel={breakdownPeriodLabel}
        dateFrom={historyDates?.startDate}
        dateTo={valuationDateISO}
      />
    </div>
  );
}

export default NetWorthContent;
