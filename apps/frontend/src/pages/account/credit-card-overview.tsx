import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { HistoryChart, type HistoryChartData } from "@/components/history-chart";
import { PrivacyToggle } from "@/components/privacy-toggle";
import { SelectedRangeChip } from "@/components/selected-range-chip";
import { creditCardState } from "@/features/spending/lib/account-balance";
import { useValuationHistory } from "@/hooks/use-valuation-history";
import type { Account, DateRange, TimePeriod } from "@/lib/types";
import { cn, formatDateISO } from "@/lib/utils";
import { isValuationComplete } from "@/lib/valuation";
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  IntervalSelector,
  PrivacyAmount,
  Skeleton,
  useDateFormatting,
} from "@wealthfolio/ui";

/** The change in a balance too small to show in any currency. */
const NEGLIGIBLE_CHANGE = 0.005;

/**
 * The top of a credit card's page: what is owed today, and how that moved over the
 * selected period. Give it the account as `key`, so another starts afresh.
 */
export function CreditCardOverview({
  account,
  dateRange,
  interval,
  onIntervalSelect,
  selectedRange,
  onSelectRange,
  onClearRange,
}: {
  account: Account;
  dateRange: DateRange | undefined;
  /** The interval button shown as picked; null while a dragged period is shown. */
  interval: TimePeriod | null;
  onIntervalSelect: (code: TimePeriod) => void;
  /** The period dragged out on the chart (YYYY-MM-DD), already applied to `dateRange`. */
  selectedRange?: { from: string; to: string } | null;
  onSelectRange?: (from: string, to: string) => void;
  onClearRange?: () => void;
}) {
  const { t } = useTranslation();
  const dateFormatting = useDateFormatting();
  const { currency } = account;
  const { valuationHistory, isLoading, isPlaceholderData, isError } = useValuationHistory(
    dateRange,
    { type: "account", accountId: account.id },
    { includeLiabilities: true },
  );

  // Balances owed are negative; the chart draws the amount owed, so more debt is higher.
  const chartData = useMemo<HistoryChartData[]>(
    () =>
      (valuationHistory ?? []).map((valuation) => {
        const owed = -Number(valuation.totalValue) || 0;
        return {
          date: valuation.valuationDate,
          totalValue: owed,
          netContribution: owed,
          currency,
          isUnavailable: !isValuationComplete(valuation.valueStatus),
        };
      }),
    [currency, valuationHistory],
  );

  if (!valuationHistory && !isError) return <Skeleton className="h-80 w-full rounded-xl md:h-96" />;

  const last = chartData.at(-1);
  const first = chartData.at(0);
  // A history that starts inside the period started from nothing owed.
  const startedInPeriod = !first || !dateRange?.from || first.date > formatDateISO(dateRange.from);
  const opening = startedInPeriod ? 0 : first.totalValue;
  const owed = last && !last.isUnavailable ? last.totalValue : undefined;
  // While a new period loads, the rows are still the previous period's.
  const isChangeKnown =
    owed !== undefined && !isPlaceholderData && (startedInPeriod || !first.isUnavailable);
  const change = isChangeKnown ? owed - opening : 0;
  const state = creditCardState(-(owed ?? 0));

  return (
    <Card className="overflow-hidden" data-testid="credit-card-overview">
      <CardHeader className="flex flex-row items-start justify-between space-y-0">
        <CardTitle className="text-md">
          <p className="text-muted-foreground text-sm font-normal">
            {state === "credit"
              ? t("spending:accountsCard.inCredit")
              : t("account:liability_overview.owed")}
            {/* A dragged period can end before today, so say which day the amount is for. */}
            {selectedRange && ` · ${dateFormatting.formatCalendarDate(selectedRange.to)}`}
          </p>
          <p className="pt-1 text-xl font-bold">
            {owed === undefined ? (
              <span className="text-muted-foreground">{t("account:not_available")}</span>
            ) : (
              <PrivacyAmount value={Math.abs(owed)} currency={currency} />
            )}
          </p>
          {/* The sign follows the amount above it, owed or in credit; the colour says
              whether it moved in the holder's favour. */}
          {Math.abs(change) >= NEGLIGIBLE_CHANGE && (
            <p className="text-muted-foreground pt-1 text-sm font-normal">
              <span className={cn(change > 0 ? "text-loss" : "text-gain")}>
                <bdi>
                  {change > 0 !== (state === "credit") ? "+" : "−"}
                  <PrivacyAmount value={Math.abs(change)} currency={currency} />
                </bdi>
              </span>{" "}
              {t("account:liability_overview.change_in_period")}
            </p>
          )}
        </CardTitle>
        <PrivacyToggle />
      </CardHeader>
      <CardContent className="p-0">
        <div className="relative h-56 w-full md:h-72">
          {selectedRange && onClearRange && (
            <SelectedRangeChip
              from={selectedRange.from}
              to={selectedRange.to}
              onClear={onClearRange}
              className="absolute end-3 top-2 z-10"
            />
          )}
          <HistoryChart
            data={chartData}
            isLoading={false}
            color="var(--loss)"
            negativeColor="var(--gain)"
            valueLabel={t("account:liability_overview.owed")}
            hideNetContribution
            onSelectRange={onSelectRange}
          />
          <IntervalSelector
            className="relative start-0 end-0 bottom-10 z-10"
            onIntervalSelect={onIntervalSelect}
            isLoading={isLoading}
            value={interval}
          />
        </div>
      </CardContent>
    </Card>
  );
}
