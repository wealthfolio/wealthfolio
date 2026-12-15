import { useReturnMethod } from "@/hooks/use-return-method";
import { accountAllTimeGain, performancePeriodPnl, presentedReturn } from "@/lib/performance";
import { AccountValuation, CurrentValuationSplit, PerformanceResult } from "@/lib/types";
import { cn, formatDate } from "@/lib/utils";
import { useIsMobileViewport } from "@/hooks/use-platform";
import { PerformanceGrid } from "@/pages/account/performance-grid";
import { RiskDetailSheet } from "@/pages/performance/risk-detail-sheet";
import {
  Button,
  Card,
  CardContent,
  CardFooter,
  CardHeader,
  CardTitle,
  GainAmount,
  GainPercent,
  Icons,
  PrivacyAmount,
  Separator,
  Skeleton,
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
  useDateFormatting,
  Spinner,
} from "@wealthfolio/ui";
import React, { useState } from "react";
import { useTranslation } from "react-i18next";

import { CashBalanceDialog } from "./cash-balance-dialog";

interface AccountMetricsProps {
  valuation?: AccountValuation | null;
  performance?: PerformanceResult | null;
  /** Omitted for accounts without performance support. Null while unavailable. */
  allTimePerformance?: PerformanceResult | null;
  cashCurrencySplit?: CurrentValuationSplit[];
  className?: string;
  compact?: boolean;
  isLoading?: boolean;
  isPerformanceLoading?: boolean;
  performanceError?: string;
  /** HOLDINGS mode accounts should use the Update Holdings sheet. */
  hideBalanceEdit?: boolean;
  balanceEditDisabled?: boolean;
  balanceLabel?: string;
  /** If true, shows holdings-mode return cards instead of transaction return cards. */
  isHoldingsMode?: boolean;
  /** The full history is selected. */
  isAllTime?: boolean;
  /** Names the account in the risk details. */
  accountName?: string;
  balanceWarning?: {
    label: string;
    onClick: () => void;
    disabled?: boolean;
    isLoading?: boolean;
  };
}

interface CashCurrencyBreakdownProps {
  cashCurrencySplit?: CurrentValuationSplit[];
  displayCurrency: string;
}

function CashCurrencyBreakdown({ cashCurrencySplit, displayCurrency }: CashCurrencyBreakdownProps) {
  const { t } = useTranslation();
  const rows =
    cashCurrencySplit?.filter((split) => Math.abs(split.valueLocal ?? split.valueBase) > 0) ?? [];

  if (rows.length <= 1) return null;

  const visibleRows = rows.slice(0, 4);
  const remainingCount = rows.length - visibleRows.length;

  return (
    <div className="text-muted-foreground text-2xs -mt-2 flex flex-wrap items-center justify-end gap-1 text-end">
      {visibleRows.map((split) => {
        const value = split.valueLocal ?? split.valueBase;
        const currency = split.valueLocal == null ? displayCurrency : split.currency;

        return (
          <span
            key={split.currency}
            className="bg-muted/30 inline-flex items-center gap-1 rounded-full px-1.5 py-0.5 leading-none"
          >
            <span className="font-medium">{split.currency}</span>
            <PrivacyAmount value={value} currency={currency} />
          </span>
        );
      })}
      {remainingCount > 0 && <span>{t("account:more_count", { count: remainingCount })}</span>}
    </div>
  );
}

const AccountMetrics: React.FC<AccountMetricsProps> = ({
  valuation,
  performance,
  allTimePerformance,
  cashCurrencySplit,
  className,
  compact = false,
  isLoading,
  isPerformanceLoading,
  performanceError,
  hideBalanceEdit = false,
  balanceEditDisabled = false,
  balanceLabel,
  isHoldingsMode = false,
  isAllTime = false,
  accountName,
  balanceWarning,
}) => {
  const dateFormatting = useDateFormatting();
  const [isEditingBalance, setIsEditingBalance] = useState(false);
  const [isRiskOpen, setIsRiskOpen] = useState(false);
  const isMobile = useIsMobileViewport();

  const { t } = useTranslation();
  const { returnView } = useReturnMethod();
  const resolvedBalanceLabel = balanceLabel ?? t("account:cash_balance");
  // Never substitute FX-converted totals for missing native balances.
  const cashBalances = cashCurrencySplit?.flatMap(({ currency, valueLocal }) =>
    currency.trim() && typeof valueLocal === "number" && Number.isFinite(valueLocal)
      ? [{ currency, balance: valueLocal }]
      : [],
  );
  const canEditBalance =
    !balanceEditDisabled &&
    Boolean(valuation?.accountId.trim()) &&
    Boolean(valuation?.accountCurrency.trim()) &&
    cashBalances !== undefined &&
    cashBalances.length === cashCurrencySplit?.length;
  // Beside the card in both branches below, so a background refetch that shows
  // the skeleton keeps the open dialog and the user's draft.
  const balanceDialog = isEditingBalance && !hideBalanceEdit && valuation && (
    <CashBalanceDialog
      key={valuation.accountId}
      accountId={valuation.accountId}
      accountCurrency={valuation.accountCurrency}
      cashBalances={cashBalances ?? []}
      disabled={!canEditBalance}
      onClose={() => setIsEditingBalance(false)}
    />
  );
  // Beside the card too, for the same reason.
  const riskSheet = performance && (
    <RiskDetailSheet
      open={isRiskOpen}
      onOpenChange={setIsRiskOpen}
      result={performance}
      itemName={accountName}
      dateRangeLabel={
        performance.period.startDate && performance.period.endDate
          ? dateFormatting.formatCalendarDateRange(
              performance.period.startDate,
              performance.period.endDate,
            )
          : ""
      }
      lines={[
        {
          id: performance.scope.id,
          name: accountName ?? "",
          result: performance,
          isActive: true,
        },
      ]}
      isMobile={isMobile}
    />
  );

  // Full skeleton only when valuation data itself is loading
  if (isLoading || !valuation)
    return (
      <>
        <Card className={className}>
          <CardHeader className="flex flex-row items-center justify-between">
            <Skeleton className="h-6 w-32" />
            <Skeleton className="h-7 w-24" />
          </CardHeader>
          <CardContent className="space-y-6">
            <Separator className="mb-4" />
            <div className="space-y-4 text-sm">
              {Array.from({ length: 4 }, (_, index) => (
                <div key={index} className="flex justify-between">
                  <Skeleton className="h-4 w-20" />
                  <Skeleton className="h-4 w-24" />
                </div>
              ))}
            </div>

            <PerformanceGrid isLoading={true} />
          </CardContent>
          <CardFooter className="flex justify-end px-3 pb-0">
            <Skeleton className="h-3 w-48" />
          </CardFooter>
        </Card>
        {balanceDialog}
        {riskSheet}
      </>
    );

  const displayCurrency = valuation?.accountCurrency || valuation?.baseCurrency;
  const performanceCurrency = performance?.scope.currency || displayCurrency;
  const performancePnl = performancePeriodPnl(performance);
  const performanceReturn = presentedReturn(performance, returnView)?.value ?? null;
  const lifetimeCurrency = allTimePerformance?.scope.currency ?? displayCurrency;
  const allTimeReturnAmount = accountAllTimeGain(valuation, allTimePerformance);
  // A first-day deposit is already in the valuation before performance has
  // two closes. Later, missing prices can hide gain without hiding flows.
  const useStoredContribution =
    allTimePerformance === undefined || allTimePerformance?.dataQuality.status === "noData";
  const flows = allTimePerformance?.attribution;
  const netContribution = useStoredContribution
    ? valuation.netContribution
    : flows && allTimePerformance?.amounts?.flows !== "missing"
      ? flows.contributions - flows.distributions
      : null;
  const contributionCurrency = useStoredContribution ? displayCurrency : lifetimeCurrency;
  const showCurrencyCodes =
    !isHoldingsMode &&
    lifetimeCurrency.toUpperCase() !== displayCurrency.toUpperCase() &&
    (allTimeReturnAmount != null || (!useStoredContribution && netContribution != null));
  const unavailable = (
    <span className="text-muted-foreground text-xs">{t("account:not_available")}</span>
  );
  const allTimeReturnValue =
    allTimeReturnAmount == null ? (
      unavailable
    ) : (
      <GainAmount value={allTimeReturnAmount} currency={lifetimeCurrency} className="text-sm" />
    );
  const unrealizedPnl = valuation.investmentMarketValue - valuation.costBasis;
  const canShowUnrealizedPnl = valuation.basisStatus === "complete";
  const unrealizedPnlValue = canShowUnrealizedPnl ? (
    <GainAmount value={unrealizedPnl} currency={displayCurrency} className="text-sm" />
  ) : (
    unavailable
  );

  // Book value includes position cost basis plus cash.
  const holdingsBookValue = valuation?.bookBasis ?? valuation?.costBasis ?? 0;

  // Different rows for Holdings vs Transactions mode
  const rows: { label: string; value: React.ReactNode; currency?: string }[] = isHoldingsMode
    ? [
        {
          label: t("account:investments"),
          value: (
            <PrivacyAmount
              value={valuation?.investmentMarketValue || 0}
              currency={displayCurrency}
            />
          ),
        },
        {
          label: t("account:book_value"),
          value: <PrivacyAmount value={holdingsBookValue} currency={displayCurrency} />,
        },
        {
          label: t("account:period_pnl"),
          value:
            performancePnl == null ? (
              <span className="text-muted-foreground text-xs">{t("account:not_available")}</span>
            ) : (
              <span className="flex items-center gap-1">
                <GainAmount
                  value={performancePnl}
                  currency={performanceCurrency}
                  className="text-sm"
                />
                {performanceReturn == null ? (
                  <span className="text-muted-foreground text-xs">
                    {t("account:not_available")}
                  </span>
                ) : (
                  <GainPercent value={performanceReturn} variant="badge" className="text-xs" />
                )}
              </span>
            ),
        },
      ]
    : [
        {
          label: t("account:investments"),
          currency: displayCurrency,
          value: (
            <PrivacyAmount
              value={valuation?.investmentMarketValue || 0}
              currency={displayCurrency}
            />
          ),
        },
        {
          label: t("account:net_contribution"),
          currency: netContribution == null ? undefined : contributionCurrency,
          value:
            netContribution == null ? (
              unavailable
            ) : (
              <PrivacyAmount value={netContribution} currency={contributionCurrency} />
            ),
        },
        {
          label: t("account:cost_basis"),
          currency: displayCurrency,
          value: <PrivacyAmount value={valuation?.costBasis || 0} currency={displayCurrency} />,
        },
        {
          label: t("account:all_time_return"),
          currency: allTimeReturnAmount == null ? undefined : lifetimeCurrency,
          value: allTimeReturnValue,
        },
        {
          label: t("account:unrealized_pnl"),
          currency: canShowUnrealizedPnl ? displayCurrency : undefined,
          value: unrealizedPnlValue,
        },
      ];

  const formattedStartDate = performance
    ? formatDate(performance.period.startDate || "", dateFormatting)
    : "";
  const formattedEndDate = performance
    ? formatDate(performance.period.endDate || "", dateFormatting)
    : "";
  const hasPerformancePeriod = Boolean(formattedStartDate && formattedEndDate);
  const lastUpdated = valuation?.calculatedAt
    ? formatDate(valuation.calculatedAt, dateFormatting)
    : null;

  return (
    <>
      <Card className={cn("flex flex-col", className)}>
        <CardHeader className="flex flex-row flex-wrap items-center justify-between gap-x-3 pb-2">
          <CardTitle className="text-lg font-bold">{resolvedBalanceLabel}</CardTitle>
          <div className="ms-auto flex items-center gap-2">
            {balanceWarning ? (
              <TooltipProvider>
                <Tooltip>
                  <TooltipTrigger
                    render={
                      <Button
                        type="button"
                        size="icon"
                        variant="ghost"
                        className="bg-warning-subtle text-warning-subtle-foreground hover:bg-warning-subtle/70 size-8 rounded-full"
                        onClick={balanceWarning.onClick}
                        disabled={balanceWarning.disabled || balanceWarning.isLoading}
                        aria-label={balanceWarning.label}
                      />
                    }
                  >
                    {balanceWarning.isLoading ? (
                      <Spinner className="size-4" />
                    ) : (
                      <Icons.AlertCircle className="size-4" />
                    )}
                  </TooltipTrigger>
                  <TooltipContent>
                    <p>{balanceWarning.label}</p>
                  </TooltipContent>
                </Tooltip>
              </TooltipProvider>
            ) : null}
            <div data-testid="account-cash-balance-value" className="text-lg font-extrabold">
              <PrivacyAmount value={valuation.cashBalance || 0} currency={displayCurrency} />
              {showCurrencyCodes && (
                <bdi className="ms-1 text-xs font-normal">{displayCurrency}</bdi>
              )}
            </div>
            {!hideBalanceEdit && (
              <TooltipProvider>
                <Tooltip>
                  <TooltipTrigger
                    render={
                      <Button
                        type="button"
                        size="icon"
                        variant="ghost"
                        className="size-8"
                        aria-label={t("account:balance_edit.title")}
                        disabled={!canEditBalance}
                        onClick={() => setIsEditingBalance(true)}
                      />
                    }
                  >
                    <Icons.Pencil className="text-muted-foreground size-4" />
                  </TooltipTrigger>
                  <TooltipContent>
                    <p>
                      {t(
                        canEditBalance
                          ? "account:balance_edit.title"
                          : "account:balance_edit.unavailable",
                      )}
                    </p>
                  </TooltipContent>
                </Tooltip>
              </TooltipProvider>
            )}
          </div>
        </CardHeader>
        <CardContent className={cn(compact ? "space-y-4 pb-2" : "space-y-6 pb-4")}>
          <div className="space-y-4">
            <CashCurrencyBreakdown
              cashCurrencySplit={cashCurrencySplit}
              displayCurrency={displayCurrency}
            />
            <Separator />
            <div className={cn(compact ? "space-y-2.5" : "space-y-4", "text-sm")}>
              {rows.map(({ label, value, currency }, idx) => (
                <div key={idx} className="flex flex-wrap justify-between gap-x-3">
                  <span className="text-muted-foreground">{label}</span>
                  <span
                    className={cn(
                      "ms-auto font-medium",
                      showCurrencyCodes && "flex items-center gap-1",
                    )}
                  >
                    {value}
                    {showCurrencyCodes && currency && (
                      <bdi className="text-muted-foreground text-xs">{currency}</bdi>
                    )}
                  </span>
                </div>
              ))}
            </div>
          </div>

          <PerformanceGrid
            performance={performance}
            isLoading={isPerformanceLoading}
            performanceError={performanceError}
            isHoldingsMode={isHoldingsMode}
            isAllTime={isAllTime}
            returnView={returnView}
            onOpenRisk={() => setIsRiskOpen(true)}
          />
        </CardContent>
        <CardFooter className="mt-auto flex flex-col items-start gap-1 px-3 pt-0 pb-3">
          {performanceError ? (
            <p className="text-muted-foreground m-0 p-0 text-xs">
              {lastUpdated && <>{t("account:last_updated", { date: lastUpdated })}</>}
            </p>
          ) : isHoldingsMode ? (
            <>
              <p className="text-muted-foreground m-0 p-0 text-xs">
                {t("account:holdings_returns_note")}
              </p>
              {lastUpdated && (
                <p className="text-muted-foreground m-0 p-0 text-xs">
                  {t("account:last_updated", { date: lastUpdated })}
                </p>
              )}
            </>
          ) : (
            <p className="text-muted-foreground m-0 p-0 text-xs">
              {hasPerformancePeriod
                ? t("account:from_to", { start: formattedStartDate, end: formattedEndDate })
                : lastUpdated
                  ? t("account:last_updated", { date: lastUpdated })
                  : ""}
            </p>
          )}
        </CardFooter>
      </Card>
      {balanceDialog}
      {riskSheet}
    </>
  );
};

export default AccountMetrics;
