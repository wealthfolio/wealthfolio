import { isValuationComplete } from "@/lib/valuation";
import { useTranslation } from "react-i18next";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { calculatePerformanceSummary, isWeb } from "@/adapters";
import { HistoryChart, type HistoryChartData } from "@/components/history-chart";
import { useHapticFeedback } from "@/hooks";
import { useCurrentValuation } from "@/hooks/use-current-account-valuations";
import { useHoldings } from "@/hooks/use-holdings";
import { HoldingsScopeNotice } from "@/components/holdings-scope-notice";
import { useValuationHistory } from "@/hooks/use-valuation-history";
import { HoldingType, isAlternativeAssetKind } from "@/lib/constants";
import { performancePeriodPnl, performanceSummaryReturn } from "@/lib/performance";
import { holdingsForSession, performanceMoneyWeightedReturn } from "@/lib/fork-performance";
import { QueryKeys } from "@/lib/query-keys";
import { useSettingsContext } from "@/lib/settings-provider";
import { PortfolioUpdateTrigger } from "@/pages/dashboard/portfolio-update-trigger";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import type { TimePeriod as UITimePeriod } from "@wealthfolio/ui";
import { GainAmount, GainPercent, IntervalSelector } from "@wealthfolio/ui";
import { SpendingDatePicker } from "@/features/spending/components/spending-date-picker";
import { PeriodNavigation } from "@/features/spending/components/period-navigation";
import { Skeleton } from "@wealthfolio/ui/components/ui/skeleton";
import { format } from "date-fns";
import { useMemo, useState } from "react";
import { HealthStatusIndicator } from "@/components/health-status-icon";
import { PrivacyToggle } from "@/components/privacy-toggle";
import type { AccountScope } from "@/lib/types";
import { accountScopeKey } from "@/pages/allocation-targets/components/target-scope";
import { AccountsSummary } from "./accounts-summary";
import {
  getDashboardChartGain,
  useDashboardChart,
  useDashboardIntraday,
  performanceCurve,
  matchesValuation,
} from "./fork-dashboard";
import { DashboardMoneyWeightedReturn } from "./fork-dashboard-parts";
import Balance from "./balance";
import SavingGoals from "./goals";
import TopHoldings from "./top-holdings";
import { useDashboardPeriod } from "./use-dashboard-period";

function getDashboardChartMinDomainSpanRatio(period: UITimePeriod | null): number {
  switch (period) {
    // A whole session rarely moves more than a percent or two; a wide floor
    // flattens a real move into a near-straight line.
    case "1D":
      return 0.004;
    case "1W":
      return 0.035;
    case "1M":
    case "3M":
      return 0.08;
    case "6M":
    case "YTD":
    case "1Y":
      return 0.16;
    case "5Y":
    case "ALL":
      return 0.2;
    default:
      return 0.12;
  }
}

function getDashboardNetContributionMaxDomainSpanRatio(
  period: UITimePeriod | null,
): number | undefined {
  switch (period) {
    case "1D":
    case "1W":
      return undefined;
    case "1M":
    case "3M":
      return 1.4;
    case "6M":
    case "YTD":
    case "1Y":
      return 2.2;
    case "5Y":
    case "ALL":
      return 2.8;
    default:
      return 1.8;
  }
}

interface DashboardContentProps {
  scope?: AccountScope;
  scopeLabel?: string;
  accountIds?: string[];
}

export function DashboardContent({
  scope = { type: "all" },
  scopeLabel,
  accountIds,
}: DashboardContentProps) {
  const { t } = useTranslation();
  const { settings } = useSettingsContext();
  const todayISO = formatZonedDateKey(new Date(), settings?.timezone);
  const period = useDashboardPeriod(todayISO);
  const { code: selectedInterval } = period;
  const isAllTime = selectedInterval === "ALL";
  const isDayChange = selectedInterval === "1D";

  const baseCurrency = settings?.baseCurrency ?? "USD";
  const scopeKey = accountScopeKey(scope);
  const intraday = useDashboardIntraday({ selectedInterval, scope, scopeKey, baseCurrency });
  const dateRange = intraday.sessionRange ?? period.range;
  const valuationHistoryRange = isAllTime ? undefined : dateRange;
  const { valuationHistory, isLoading: isValuationHistoryLoading } = useValuationHistory(
    valuationHistoryRange,
    scope,
    { keepPrevious: false, enabled: !isDayChange || !intraday.isIntradayLoading },
  );

  const {
    currentValuation: portfolioCurrentValuation,
    isLoading: isCurrentValuationLoading,
    error: currentValuationError,
  } = useCurrentValuation(scope, { includeAccounts: true });
  const { triggerHaptic } = useHapticFeedback();
  const totalValue = portfolioCurrentValuation?.summary.totalValueBase ?? 0;

  const chartData = useMemo(
    () =>
      valuationHistory?.map((item) => ({
        // The chart skips partial values on days with missing conversion data.
        isUnavailable: !isValuationComplete(item.valueStatus),
        date: item.valuationDate,
        totalValue: item.totalValueBase,
        netContribution: item.netContributionBase,
        currency: item.baseCurrency ?? baseCurrency,
      })) ?? [],
    [valuationHistory, baseCurrency],
  );
  const forkChart = useDashboardChart({
    intraday,
    totalValue,
    baseCurrency,
    dailyChartData: chartData,
  });

  const isInitialHistoryLoading = !valuationHistory && isValuationHistoryLoading;
  const isChartLoading =
    intraday.isIntradayLoading || (!forkChart.hasIntradayData && isInitialHistoryLoading);
  // On a cold web scope, account cards can issue several costly reads. Give
  // the chart's selected data source and the main balance a head start.
  const loadDetails = !isWeb || !isChartLoading;
  const holdingsQuery = useHoldings(scope, { enabled: loadDetails });
  const { holdings: rawHoldings, isComplete: isHoldingsComplete } = holdingsQuery;
  const allHoldings = useMemo(
    () => holdingsForSession(rawHoldings, intraday.sessionDate),
    [rawHoldings, intraday.sessionDate],
  );
  const isHoldingsLoading = !loadDetails || holdingsQuery.isLoading;

  // Filter holdings for display (exclude alternative assets and cash for TopHoldings)
  const holdings = useMemo(() => {
    if (!allHoldings) return [];
    return allHoldings.filter((h) => {
      // Exclude cash holdings from display
      if (h.holdingType === HoldingType.CASH) return false;
      // Exclude alternative assets from display
      if (h.assetKind && isAlternativeAssetKind(h.assetKind)) return false;
      return true;
    });
  }, [allHoldings]);

  const startDate =
    !isAllTime && dateRange?.from ? format(dateRange.from, "yyyy-MM-dd") : undefined;
  const endDate = !isAllTime && dateRange?.to ? format(dateRange.to, "yyyy-MM-dd") : undefined;
  const datesReady = isAllTime || (!!startDate && !!endDate);

  const {
    data: portfolioPerformance,
    isLoading: isPortfolioPerformanceLoading,
    isPlaceholderData: isPerformancePlaceholder,
  } = useQuery({
    queryKey: [QueryKeys.PERFORMANCE_SUMMARY, "dashboard", scopeKey, startDate, endDate],
    queryFn: () =>
      calculatePerformanceSummary({
        itemType: "account",
        itemId: scope.type === "all" ? "portfolio:all" : scopeKey,
        startDate,
        endDate,
        filter: scope,
        profile: "dashboard",
      }),
    enabled: loadDetails && datesReady,
    placeholderData: isWeb || isDayChange ? undefined : keepPreviousData,
    staleTime: 30 * 1000,
    retry: 1,
  });

  const hasIncompleteHistory =
    valuationHistory?.some((point) => !isValuationComplete(point.valueStatus)) ?? false;
  const hasIncompletePeriod =
    ((endDate === undefined || endDate >= todayISO) &&
      !isValuationComplete(portfolioCurrentValuation?.summary.valueStatus)) ||
    hasIncompleteHistory;
  const shortPeriod = isDayChange || selectedInterval === "1W";
  const performance =
    hasIncompletePeriod || (isDayChange && isHoldingsComplete === false)
      ? undefined
      : portfolioPerformance;
  const gainLossAmount = performancePeriodPnl(performance);
  const simpleReturn = performanceSummaryReturn(performance);
  const moneyWeightedReturn = isDayChange ? null : performanceMoneyWeightedReturn(performance);
  const isGainLoading =
    !loadDetails ||
    isPortfolioPerformanceLoading ||
    (isDayChange && (isHoldingsLoading || isCurrentValuationLoading));
  const isCurrentValuationUnavailable =
    !isCurrentValuationLoading &&
    (!isValuationComplete(portfolioCurrentValuation?.summary.valueStatus) ||
      (!portfolioCurrentValuation && Boolean(currentValuationError)));
  const portfolioSourceDataAsOf =
    portfolioCurrentValuation?.summary.sourceDataAsOf ??
    (!isCurrentValuationUnavailable
      ? valuationHistory?.[valuationHistory.length - 1]?.calculatedAt
      : undefined);

  const performancePeriod = !isPerformancePlaceholder ? portfolioPerformance?.period : undefined;
  // The first observation can be hours or days after the period opened.
  const openingDate = performancePeriod?.startDate ?? (isDayChange ? startDate : undefined);
  const openingPoint = openingDate
    ? chartData.find((point) => point.date === openingDate)
    : chartData[0];
  const endPoint = chartData.at(-1);
  const performanceEnd = endPoint?.date === performancePeriod?.endDate ? endPoint : undefined;
  const baseline =
    openingPoint && !openingPoint.isUnavailable && openingPoint.currency === baseCurrency
      ? openingPoint
      : undefined;
  const displayData = useMemo(
    () =>
      shortPeriod
        ? performanceCurve(forkChart.chartData, baseline, performanceEnd, gainLossAmount)
        : forkChart.chartData,
    [shortPeriod, forkChart.chartData, baseline, performanceEnd, gainLossAmount],
  );
  const referenceValue =
    !isAllTime && (isDayChange || displayData.length > 1) ? baseline?.totalValue : undefined;
  const [activePoint, setActivePoint] = useState<HistoryChartData | null>(null);
  const hoveredPoint =
    activePoint && !isChartLoading && displayData.includes(activePoint) ? activePoint : null;
  let hoveredGain = null;
  if (hoveredPoint) {
    if (matchesValuation(hoveredPoint, performanceEnd)) {
      hoveredGain = { amount: gainLossAmount, percent: simpleReturn };
    } else if (
      baseline &&
      hoveredPoint.date.slice(0, 10) >= baseline.date &&
      !hasIncompleteHistory &&
      (!shortPeriod || gainLossAmount != null)
    ) {
      hoveredGain = getDashboardChartGain(hoveredPoint, baseline, performance?.summary?.method);
    } else if (!isGainLoading) {
      hoveredGain = { amount: null, percent: null };
    }
  }
  const displayedCurrency = hoveredPoint?.currency ?? baseCurrency;
  const displayedGain = hoveredGain ? hoveredGain.amount : gainLossAmount;
  const displayedReturn = hoveredGain ? hoveredGain.percent : simpleReturn;

  const chartMinDomainSpanRatio = useMemo(
    () => getDashboardChartMinDomainSpanRatio(selectedInterval),
    [selectedInterval],
  );
  const chartNetContributionMaxDomainSpanRatio = useMemo(
    () => getDashboardNetContributionMaxDomainSpanRatio(selectedInterval),
    [selectedInterval],
  );

  const isNegative = totalValue < 0;

  return (
    <div className="flex min-h-full flex-col">
      <div className="px-4 pt-2 pb-6 md:px-6 md:pb-2 lg:px-8">
        <div className="min-w-0">
          {scope.type === "portfolio" && scopeLabel && (
            <p className="text-muted-foreground mb-1 truncate text-xs" title={scopeLabel}>
              {scopeLabel}
            </p>
          )}
          <div
            className="flex max-w-full flex-wrap items-center gap-x-1"
            data-testid="dashboard-period-header"
          >
            <div
              className="text-muted-foreground/80 text-2xs font-semibold tracking-[0.12em] uppercase"
              data-testid="dashboard-period-caption"
            >
              {t("dashboard:tabs.investments")} · {period.label}
            </div>
            <PeriodNavigation navigation={period.navigation} />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            {period.isHistorical && (
              <span
                className={`text-muted-foreground w-full text-xs${hoveredPoint ? " invisible" : ""}`}
              >
                {t("common:currentValue")}
              </span>
            )}
            <PortfolioUpdateTrigger
              lastCalculatedAt={portfolioSourceDataAsOf}
              notices={portfolioCurrentValuation?.summary.warnings}
            >
              <Balance
                isLoading={!hoveredPoint && isCurrentValuationLoading}
                isUnavailable={!hoveredPoint && isCurrentValuationUnavailable}
                targetValue={hoveredPoint?.balanceValue ?? hoveredPoint?.totalValue ?? totalValue}
                currency={displayedCurrency}
                displayCurrency={true}
              />
            </PortfolioUpdateTrigger>
            <PrivacyToggle variant="ghost" />
            <HealthStatusIndicator />
          </div>
          <div className="text-md flex min-h-5 flex-wrap items-center gap-x-3">
            {isGainLoading && !hoveredGain ? (
              <div className="flex items-center gap-3">
                <Skeleton className="h-4 w-24" />
                <div className="border-secondary my-1 border-e pe-2" />
                <Skeleton className="h-4 w-16" />
              </div>
            ) : (
              <>
                {displayedGain == null ? (
                  <span className="text-muted-foreground lg:text-md text-sm font-light">
                    {t("performance:not_available")}
                  </span>
                ) : (
                  <GainAmount
                    className="lg:text-md text-sm font-light"
                    value={displayedGain}
                    currency={displayedCurrency}
                    displayCurrency={false}
                  />
                )}
                {/* Stretch: the row centres its items, so an empty divider has no height. */}
                <div className="border-secondary my-1 self-stretch border-e pe-2" />
                {displayedReturn == null ? (
                  <span className="text-muted-foreground lg:text-md text-sm font-light">
                    {t("performance:not_available")}
                  </span>
                ) : (
                  <GainPercent
                    className="lg:text-md text-sm font-light"
                    value={displayedReturn}
                    animated={true}
                  />
                )}
                {!hoveredPoint && <DashboardMoneyWeightedReturn value={moneyWeightedReturn} />}
              </>
            )}
            {period.isHistorical && (
              <span className="text-muted-foreground text-sm font-light">
                {t("common:periodReturn", { period: period.label })}
              </span>
            )}
          </div>
        </div>
      </div>

      <div
        className="flex grow flex-col"
        style={{
          backgroundImage: isNegative
            ? `linear-gradient(to top, color-mix(in srgb, var(--loss) 30%, transparent), color-mix(in srgb, var(--loss) 15%, transparent) 50%, transparent 100%)`
            : `linear-gradient(to top, color-mix(in srgb, var(--investments) 30%, transparent), color-mix(in srgb, var(--investments) 15%, transparent) 50%, transparent 100%)`,
        }}
      >
        <div className="h-70">
          <HistoryChart
            data={displayData}
            isLoading={isChartLoading}
            scaleMode="fit-visible"
            minDomainSpanRatio={chartMinDomainSpanRatio}
            netContributionMaxDomainSpanRatio={chartNetContributionMaxDomainSpanRatio}
            timeDomain={forkChart.timeDomain}
            referenceValue={referenceValue}
            onActivePointChange={setActivePoint}
            keepTooltipWithinChart
            color={
              shortPeriod && gainLossAmount != null && gainLossAmount < 0
                ? "var(--loss)"
                : "var(--investments)"
            }
          />
          {forkChart.chartData.length > 0 && (
            <div className="flex w-full justify-center">
              <div className="pointer-events-auto relative z-20 flex w-full max-w-screen-sm min-w-0 items-center justify-center gap-1.5 pe-4 sm:max-w-screen-md md:max-w-2xl md:pe-0 lg:max-w-3xl">
                <IntervalSelector
                  className="w-auto"
                  onIntervalSelect={period.selectPreset}
                  onHaptic={triggerHaptic}
                  isLoading={isChartLoading}
                  value={period.selectedPreset}
                />
                <SpendingDatePicker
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

        {/* Two columns once the content area, not the window (the sidebar may be open),
            fits Accounts beside the 24rem right column. */}
        <div className="@container grow px-4 pt-14 pb-[var(--mobile-nav-total-offset)] md:px-6 md:pt-12 md:pb-6 lg:px-10 lg:pt-14 lg:pb-8">
          <div className="grid grid-cols-1 gap-8 @min-[53rem]:grid-cols-[minmax(0,2fr)_minmax(24rem,1fr)] @min-[53rem]:gap-20">
            <div>
              <AccountsSummary
                accountIds={accountIds}
                dateRange={dateRange}
                isAllTime={isAllTime}
                isDayChange={isDayChange}
                loadDetails={loadDetails}
                currentAccountValuations={portfolioCurrentValuation?.accounts}
                isLoadingCurrentValuations={isCurrentValuationLoading}
              />
            </div>
            <div className="space-y-6">
              <HoldingsScopeNotice {...holdingsQuery} />
              {(holdingsQuery.isComplete || isHoldingsLoading) && (
                <TopHoldings
                  holdings={holdings}
                  isLoading={isHoldingsLoading}
                  baseCurrency={baseCurrency}
                />
              )}
              <SavingGoals />
            </div>
          </div>
        </div>
      </div>
    </div>
  );
}

export default DashboardContent;
