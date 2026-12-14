import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { searchActivities } from "@/adapters";
import { HistoryChart, type HistoryChartData } from "@/components/history-chart";
import { PrivacyToggle } from "@/components/privacy-toggle";
import { SelectedRangeChip } from "@/components/selected-range-chip";
import { useLiabilities } from "@/hooks/use-liabilities";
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

function dayKey(date: ActivityDetails["date"]): string {
  return (typeof date === "string" ? date : date.toISOString()).slice(0, 10);
}

/**
 * Amount owed at the end of each day with activity, from the running balance the activity
 * search returns for a credit-card account (negative while money is owed). A credit balance
 * (the card owes you) comes out negative. Wealthfolio keeps no valuation history for these
 * accounts, so this is the history to chart.
 */
export function owedByDay(activities: ActivityDetails[], currency: string): HistoryChartData[] {
  const byDay = new Map<string, number>();
  for (const activity of activities) {
    if (activity.cashBalance == null || activity.cashBalance === "") continue;
    const balance = Number(activity.cashBalance);
    if (!Number.isFinite(balance)) continue;
    byDay.set(dayKey(activity.date), balance === 0 ? 0 : -balance);
  }
  return [...byDay.entries()]
    .sort(([a], [b]) => a.localeCompare(b))
    .map(([date, owed]) => ({ date, totalValue: owed, netContribution: owed, currency }));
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
  /** End of a period dragged out on the chart; undefined runs to today. */
  dateTo?: Date;
  /** The interval button shown as picked; null while a dragged period is shown. */
  interval: TimePeriod | null;
  onIntervalSelect: (code: TimePeriod) => void;
  customRange?: { from: string; to: string } | null;
  onSelectRange?: (from: string, to: string) => void;
  onClearRange?: () => void;
}) {
  const { t } = useTranslation();
  const { items, isLoading: isLiabilitiesLoading } = useLiabilities();
  const path = `/accounts/${encodeURIComponent(accountId)}`;
  const owed = items.find((item) => item.path === path)?.owed ?? 0;

  const { data: history = [], isLoading: isHistoryLoading } = useQuery({
    queryKey: [QueryKeys.ACTIVITIES, "liabilityBalance", accountId, currency],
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
      return owedByDay(activities, currency);
    },
    enabled: Boolean(accountId),
  });

  const chartData = useMemo(() => {
    if (!history.length) return history;
    const today = new Date().toISOString().slice(0, 10);
    const end = dateTo ? formatDateISO(dateTo) : today;
    const from = dateFrom ? formatDateISO(dateFrom) : undefined;
    // Carry the balance into the period's first day and out to today, so the line spans
    // the whole period instead of starting and stopping at the first and last purchase.
    const before = from ? history.filter((point) => point.date < from).at(-1) : undefined;
    const inPeriod = history.filter((point) => (!from || point.date >= from) && point.date <= end);
    const points = [...(before && from ? [{ ...before, date: from }] : []), ...inPeriod];
    const last = points.at(-1) ?? before;
    if (last && last.date < end) points.push({ ...last, date: end });
    return points;
  }, [history, dateFrom, dateTo]);

  const first = chartData[0];
  const lastPoint = chartData.at(-1);
  const change = first && lastPoint ? lastPoint.totalValue - first.totalValue : 0;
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
              {owed > 0 ? (
                <PrivacyAmount value={owed} currency={currency} />
              ) : (
                t("account:liability_overview.paid_off")
              )}
            </p>
          )}
          {first && Math.abs(change) >= 0.005 && (
            <p className="text-muted-foreground pt-1 text-sm font-normal">
              <span className={change > 0 ? "text-destructive" : "text-success"}>
                {change > 0 ? "+" : "−"}
                <PrivacyAmount value={Math.abs(change)} currency={currency} />
              </span>{" "}
              {t("account:liability_overview.change_in_period")}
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
