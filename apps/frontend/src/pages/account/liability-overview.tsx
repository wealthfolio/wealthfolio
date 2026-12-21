import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { searchActivities } from "@/adapters";
import { HistoryChart, type HistoryChartData } from "@/components/history-chart";
import { PrivacyToggle } from "@/components/privacy-toggle";
import { SelectedRangeChip } from "@/components/selected-range-chip";
import { formatZonedDateKey } from "@/features/spending/lib/timezone";
import { useLiabilities } from "@/hooks/use-liabilities";
import { isAllTimeStartDate } from "@/lib/performance-date-range";
import { QueryKeys } from "@/lib/query-keys";
import { formatDateISO } from "@/lib/utils";
import type { ActivityDetails, TimePeriod } from "@/lib/types";
import {
  Card,
  CardContent,
  CardHeader,
  CardTitle,
  IntervalSelector,
  PrivacyAmount,
  Skeleton,
} from "@wealthfolio/ui";

const BALANCE_HISTORY_PAGE_SIZE = 1000;

/** The calendar day (YYYY-MM-DD) an activity belongs to in the app timezone. */
function dayKey(date: ActivityDetails["date"], timezone?: string): string {
  const value = new Date(date);
  return Number.isNaN(value.getTime()) ? date.slice(0, 10) : formatZonedDateKey(value, timezone);
}

function nextDay(day: string): string {
  const date = new Date(`${day}T00:00:00Z`);
  date.setUTCDate(date.getUTCDate() + 1);
  return date.toISOString().slice(0, 10);
}

/** One point per calendar day, each carrying the last known balance, up to `until` (excluded). */
function fillDays(points: HistoryChartData[], until?: string): HistoryChartData[] {
  return points.flatMap((point, index) => {
    const stop = points[index + 1]?.date ?? until ?? nextDay(point.date);
    const days: HistoryChartData[] = [];
    for (let date = point.date; date < stop; date = nextDay(date)) days.push({ ...point, date });
    return days;
  });
}

/**
 * The chart's points for a period (`from` to `end`, YYYY-MM-DD) and the balance it opened
 * with. The balance is carried into the period's first day, over quiet days and out to its
 * end, so the line spans the whole period with one point per calendar day. `startsFromNothing` says a history
 * beginning inside the period opened at zero (the account had no activity before it).
 */
export function periodSeries(
  history: HistoryChartData[],
  { from, end, startsFromNothing }: { from?: string; end: string; startsFromNothing: boolean },
): { points: HistoryChartData[]; opening: number | undefined } {
  if (!history.length) return { points: history, opening: undefined };
  const before = from ? history.filter((point) => point.date < from).at(-1) : undefined;
  const inPeriod = history.filter((point) => (!from || point.date >= from) && point.date <= end);
  const points = [...inPeriod];
  const carried =
    before ?? (startsFromNothing && from ? { ...history[0], totalValue: 0 } : undefined);
  if (from && carried && points[0]?.date !== from) points.unshift({ ...carried, date: from });
  const opening = carried ? carried.totalValue : points[0]?.totalValue;
  return { points: fillDays(points, nextDay(end)), opening };
}

/** Whether a balance existed at any time in the period, one it opened with and cleared included. */
export function hasBalanceInPeriod(
  history: HistoryChartData[],
  period: Parameters<typeof periodSeries>[1],
): boolean {
  const { points, opening } = periodSeries(history, period);
  return Boolean(opening) || points.some((point) => point.totalValue !== 0);
}

/**
 * Amount owed at the end of each day, from the running balance the activity search returns
 * for a credit-card account (negative while money is owed). A credit balance (the card owes
 * you) comes out negative. Wealthfolio keeps no valuation history for these accounts, so this
 * is the history to chart. Only balances in the account's currency are used: the ledger keeps
 * one running balance per currency, and they cannot be summed without an exchange rate.
 * Days without activity carry the previous balance, so every day has a point.
 */
export function owedByDay(
  activities: ActivityDetails[],
  currency: string,
  timezone?: string,
): HistoryChartData[] {
  const byDay = new Map<string, number>();
  for (const activity of activities) {
    if (activity.cashBalance == null || activity.cashBalance === "") continue;
    if (activity.cashBalanceCurrency && activity.cashBalanceCurrency !== currency) continue;
    const balance = Number(activity.cashBalance);
    if (!Number.isFinite(balance)) continue;
    byDay.set(dayKey(activity.date, timezone), balance === 0 ? 0 : -balance);
  }
  const days = [...byDay.entries()].sort(([a], [b]) => a.localeCompare(b));
  return fillDays(
    days.map(([date, owed]) => ({ date, totalValue: owed, netContribution: owed, currency })),
  );
}

/** The other currencies this account keeps a running balance in. */
export function otherBalanceCurrencies(activities: ActivityDetails[], currency: string): string[] {
  const currencies = new Set<string>();
  for (const { cashBalance, cashBalanceCurrency } of activities) {
    if (cashBalance == null || cashBalance === "") continue;
    if (cashBalanceCurrency && cashBalanceCurrency !== currency) {
      currencies.add(cashBalanceCurrency);
    }
  }
  return [...currencies].sort();
}

/**
 * The top of a credit card's (or other liability account's) page: what is owed today and
 * how that balance moved over the selected period, like a bank account's balance header.
 */
export function LiabilityOverview({
  accountId,
  currency,
  dateFrom,
  dateTo,
  timezone,
  interval,
  onIntervalSelect,
  customRange,
  onSelectRange,
  onClearRange,
}: {
  accountId: string;
  currency: string;
  /** Start of the selected period; undefined for all time. */
  dateFrom: Date | undefined;
  /** End of the selected period; undefined runs to today. */
  dateTo?: Date;
  /** The app timezone, which decides the day each activity and "today" fall on. */
  timezone?: string;
  /** The interval button shown as picked; null while a dragged period is shown. */
  interval: TimePeriod | null;
  onIntervalSelect: (code: TimePeriod) => void;
  customRange?: { from: string; to: string } | null;
  onSelectRange?: (from: string, to: string) => void;
  onClearRange?: () => void;
}) {
  const { t } = useTranslation();
  const {
    items,
    currency: owedCurrency,
    isLoading: isLiabilitiesLoading,
    isError: isLiabilitiesError,
  } = useLiabilities();
  const path = `/accounts/${encodeURIComponent(accountId)}`;
  const item = items.find((entry) => entry.path === path);
  const owed = item?.owed ?? 0;
  const isOwedUnavailable = isLiabilitiesError || Boolean(item?.unavailable);

  const { data: histories, isLoading: isHistoryLoading } = useQuery({
    queryKey: [QueryKeys.ACTIVITIES, "liabilityBalances", accountId, currency, timezone],
    queryFn: async () => {
      const activities: ActivityDetails[] = [];
      for (let page = 0; ; page += 1) {
        const response = await searchActivities(
          page,
          BALANCE_HISTORY_PAGE_SIZE,
          { accountIds: [accountId] },
          "",
          { id: "date", desc: false },
          { includeCashBalances: true },
        );
        activities.push(...response.data);
        if (response.data.length < BALANCE_HISTORY_PAGE_SIZE) break;
      }
      return [currency, ...otherBalanceCurrencies(activities, currency)].map((code) => ({
        currency: code,
        points: owedByDay(activities, code, timezone),
      }));
    },
    enabled: Boolean(accountId),
  });

  const {
    points: chartData,
    opening,
    omitted,
  } = useMemo(() => {
    const period = {
      from: dateFrom ? formatDateISO(dateFrom) : undefined,
      end: dateTo ? formatDateISO(dateTo) : formatZonedDateKey(new Date(), timezone),
      startsFromNothing: Boolean(dateFrom && !isAllTimeStartDate(dateFrom)),
    };
    const [own, ...others] = histories ?? [];
    return {
      ...periodSeries(own?.points ?? [], period),
      // Balances in other currencies cannot be added to the line, so they are named instead.
      omitted: others
        .filter(({ points }) => hasBalanceInPeriod(points, period))
        .map((other) => other.currency),
    };
  }, [histories, dateFrom, dateTo, timezone]);

  const lastPoint = chartData.at(-1);
  const change = opening !== undefined && lastPoint ? lastPoint.totalValue - opening : 0;
  const isLoading = isLiabilitiesLoading || isHistoryLoading;

  return (
    <Card className="overflow-hidden" data-testid="liability-overview">
      <CardHeader className="flex flex-row items-start justify-between space-y-0">
        <CardTitle className="text-md">
          <p className="text-muted-foreground text-sm font-normal">
            {t("account:liability_overview.owed")}
          </p>
          {isLiabilitiesLoading ? (
            <Skeleton className="mt-1 h-7 w-32" />
          ) : (
            <p className="pt-1 text-xl font-bold">
              {isOwedUnavailable ? (
                t("account:liability_overview.unavailable")
              ) : owed > 0 ? (
                <PrivacyAmount value={owed} currency={owedCurrency ?? currency} />
              ) : (
                t("account:liability_overview.paid_off")
              )}
            </p>
          )}
          {omitted.length === 0 && lastPoint && Math.abs(change) >= 0.005 && (
            <p className="text-muted-foreground pt-1 text-sm font-normal">
              <span className={change > 0 ? "text-loss" : "text-gain"}>
                {change > 0 ? "+" : "−"}
                <PrivacyAmount value={Math.abs(change)} currency={currency} />
              </span>{" "}
              {t("account:liability_overview.change_in_period")}
            </p>
          )}
          {omitted.length > 0 && (
            <p
              className="text-muted-foreground pt-1 text-sm font-normal"
              data-testid="liability-history-incomplete"
            >
              {t("account:liability_overview.history_incomplete", {
                currencies: omitted.join(", "),
              })}
            </p>
          )}
        </CardTitle>
        <PrivacyToggle />
      </CardHeader>
      <CardContent className="p-0">
        <div className="relative h-72 w-full">
          {customRange && onClearRange && (
            <SelectedRangeChip
              from={customRange.from}
              to={customRange.to}
              onClear={onClearRange}
              className="absolute end-3 top-2 z-10"
            />
          )}
          {/* Owed is drawn red; only a credit balance, below zero, is green. */}
          <HistoryChart
            data={chartData}
            isLoading={isLoading}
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
